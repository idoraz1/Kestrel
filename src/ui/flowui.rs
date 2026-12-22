//! The visual flow builder: blocks on a canvas with branches side by side, an editor for the
//! chosen block, a chat to try the flow in without sending anything, and ready-made flows.

use super::boxui::{box_preview, field_chips, rich_para};
use super::extra::{fixed_child, text_area, text_field, wrap_row};
use super::*;
use crate::desk::{BoxMsg, BoxStyle};
use crate::flows::{Act, Case, Check, Env, Flow, Got, Kind, ONCE, Run, State, Step, Test, Tick, Trigger, Way, find, place, walk};

const W: f32 = 250.0;
const H: f32 = 60.0;
/// Between two blocks, with the + in the middle.
const GAP: f32 = 46.0;
const SIDE: f32 = 26.0;
/// From a block that branches down to its branches, with their names.
const FORK: f32 = 62.0;

/// Where a new block goes: under which block (0 = the start), in which branch, at which place.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Spot {
    under: u64,
    branch: usize,
    at: usize,
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Pane {
    #[default]
    Start,
    Block(u64),
    Add(Spot),
    Try,
}

pub(super) struct Editor {
    flow: Flow,
    pane: Pane,
    sim: Option<Sim>,
    /// Earlier versions, for Undo.
    undo: Vec<Flow>,
    /// What's on disk, to save only changes.
    stored: Flow,
    changed: Option<Instant>,
    /// The start's words, as typed.
    words: String,
    /// Bring this block into view.
    show: Option<u64>,
    /// How big the canvas is drawn; 0 until it was fitted to the window once.
    zoom: f32,
    /// Put the middle of the canvas in the middle of the view.
    centre: bool,
}

impl Editor {
    pub fn new(flow: Flow) -> Self {
        let words = if let Trigger::Keywords { words } = &flow.trigger { words.join(", ") } else { String::new() };
        Self { stored: flow.clone(), flow, pane: Pane::Start, sim: None, undo: Vec::new(), changed: None, words, show: None, zoom: 0.0, centre: true }
    }

    fn remember(&mut self) {
        self.undo.push(self.flow.clone());
        if self.undo.len() > 60 {
            self.undo.remove(0);
        }
    }
}

enum Do {
    Pane(Pane),
    Delete(u64),
    Copy(u64),
    Move(u64, Spot),
}

// ------------------------------------------------------------ the blocks' faces

/// Icon, name and one line of explanation for every block you can add.
fn palette() -> Vec<(&'static str, Vec<(Kind, Icon, &'static str, &'static str)>)> {
    let t = String::new;
    vec![
        ("Say", vec![
            (Kind::Message { text: t() }, Icon::Chat, "Text message", "Send a text"),
            (Kind::Menu { title: t(), body: t(), footer: t(), style: BoxStyle::Poll, ways: vec![Way::default(), Way::default()], again: tr("Please choose one of the options.").into(), other: Vec::new(), save: t() }, Icon::Options, "Message box", "A title and options, each with its own way on"),
            (Kind::Ask { question: t(), save: t(), check: Check::Text, again: t() }, Icon::Ask, "Question", "Ask something and keep the answer"),
            (Kind::File { path: t(), caption: t() }, Icon::Photo, "Photo or file", "Send something from this PC"),
            (Kind::Claude { instructions: t(), turns: 3, person: Vec::new() }, Icon::Sparkle, "Claude answers", "AI talks with them, following your instructions"),
        ]),
        ("Decide", vec![
            (Kind::If { cases: vec![Case::default()], other: Vec::new() }, Icon::Branch, "Condition", "Go different ways, by what they wrote or answered"),
            (Kind::Hours { from: 9, to: 18, days: vec![0, 1, 2, 3, 4], open: Vec::new(), closed: Vec::new() }, Icon::Clock, "Opening hours", "One way when you're open, another when closed"),
            (Kind::Wait { minutes: 60, stop_if_reply: false }, Icon::Timer, "Wait", "Go on after minutes, hours or days"),
        ]),
        ("Do", vec![
            (Kind::Notify { text: t() }, Icon::Bell, "Notify me", "A notification on this PC"),
            (Kind::Remind { minutes: 60, text: t(), unless_reply: false }, Icon::Alarm, "Remind me", "A reminder on the chat"),
            (Kind::Stage { stage: t() }, Icon::Board, "Move on the board", "Put the chat in a column"),
            (Kind::Note { text: t() }, Icon::Note, "Write a note", "Add a line to the chat's private note"),
            (Kind::List { list: t(), remove: false }, Icon::Tag, "WhatsApp list", "Add the chat to one of your lists, or take it off"),
            (Kind::React { emoji: "👍".into() }, Icon::Smile, "React", "An emoji on their last message"),
            (Kind::Read, Icon::Check, "Mark as read", "Blue ticks for what they wrote"),
            (Kind::Set { name: t(), value: t() }, Icon::Bookmark, "Save a value", "Keep a text under a name"),
            (Kind::Http { url: t(), body: t(), save: t(), part: t() }, Icon::Web, "Web request", "Ask another system and keep its answer"),
        ]),
        ("Go on", vec![
            (Kind::Jump { to: 0 }, Icon::Jump, "Go to a block", "Back to the menu, for example"),
            (Kind::RunFlow { flow: 0 }, Icon::Flow, "Another flow", "Continue in a different flow"),
            (Kind::HandOver { text: t() }, Icon::Hand, "Hand over to me", "Tells you, and leaves the chat to you"),
            (Kind::Stop, Icon::Close, "Stop", "End the flow here"),
        ]),
    ]
}

fn minutes_text(m: u32) -> String {
    match m {
        m if m >= 1440 && m % 1440 == 0 => format!("{} {}", m / 1440, tr(if m == 1440 { "day" } else { "days" })),
        m if m >= 60 && m % 60 == 0 => format!("{} {}", m / 60, tr(if m == 60 { "hour" } else { "hours" })),
        m => format!("{m} {}", tr("minutes")),
    }
}

fn test_text(t: &Test) -> String {
    match t {
        Test::Says { words } => format!("{} {}", tr("They wrote"), words.join(", ")),
        Test::Answer { name, op, value } => {
            let o = OPS.iter().find(|o| o.0 == op).map_or("is", |o| o.1);
            format!("{name} {} {}", tr(o), if matches!(op.as_str(), "empty" | "filled") { "" } else { value })
        }
        Test::Saved => tr("In my contacts").into(),
        Test::Stage { stage } => format!("{}: {}", tr("Board"), tr(stage)),
        Test::InList { list } => format!("{}: {list}", tr("In the list")),
        Test::Away => tr("I'm away from the PC").into(),
    }
}

const OPS: [(&str, &str); 7] = [("is", "is"), ("not", "is not"), ("has", "contains"), ("more", "is more than"), ("less", "is less than"), ("filled", "is filled in"), ("empty", "is empty")];

/// Icon, name, and what this block says or does.
fn face(k: &Kind, flows: &[(u64, String)], steps: &[Step]) -> (Icon, &'static str, String) {
    let (icon, name) = palette().into_iter().flat_map(|(_, v)| v).find(|(x, ..)| std::mem::discriminant(x) == std::mem::discriminant(k)).map_or((Icon::Bolt, "Block"), |(_, i, n, _)| (i, n));
    let text = match k {
        Kind::Message { text } | Kind::Note { text } | Kind::Notify { text } | Kind::HandOver { text } => text.clone(),
        Kind::Menu { title, body, .. } => if title.trim().is_empty() { body.clone() } else { title.clone() },
        Kind::Ask { question, save, .. } => if save.trim().is_empty() { question.clone() } else { format!("{question}  → {{{}}}", save.trim()) },
        Kind::File { path, caption } => {
            let f = std::path::Path::new(path).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
            if caption.is_empty() { f } else { format!("{f} · {caption}") }
        }
        Kind::Claude { instructions, .. } => instructions.clone(),
        Kind::If { cases, .. } => cases.iter().map(|c| test_text(&c.test)).collect::<Vec<_>>().join(" / "),
        Kind::Hours { from, to, .. } => format!("{from:02}:00–{to:02}:00"),
        Kind::Wait { minutes, stop_if_reply } => format!("{}{}", minutes_text(*minutes), if *stop_if_reply { format!(" · {}", tr("ends if they answer")) } else { String::new() }),
        Kind::Remind { minutes, text, .. } => format!("{} {}: {text}", tr("in"), minutes_text(*minutes)),
        Kind::Stage { stage } => tr(stage).to_string(),
        Kind::List { list, remove } => format!("{} {list}", if *remove { "−" } else { "+" }),
        Kind::React { emoji } => emoji.clone(),
        Kind::Set { name, value } => format!("{{{name}}} = {value}"),
        Kind::Http { url, .. } => url.clone(),
        Kind::Jump { to } => find(steps, *to).map(|s| {
            let (_, n, t) = face_short(&s.kind);
            format!("{}: {t}", tr(n))
        }).unwrap_or_default(),
        Kind::RunFlow { flow } => flows.iter().find(|f| f.0 == *flow).map(|f| f.1.clone()).unwrap_or_default(),
        Kind::Read | Kind::Stop => String::new(),
    };
    (icon, name, text.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn face_short(k: &Kind) -> (Icon, &'static str, String) {
    if matches!(k, Kind::Jump { .. }) { (Icon::Jump, "Go to a block", String::new()) } else { face(k, &[], &[]) }
}

/// The names over a block's branches.
fn branch_names(k: &Kind) -> Vec<String> {
    match k {
        Kind::Menu { ways, .. } if !ways.is_empty() => ways.iter().map(|w| if w.text.trim().is_empty() { "…".into() } else { w.text.clone() }).chain([tr("Something else").to_string()]).collect(),
        Kind::If { cases, .. } => cases.iter().map(|c| test_text(&c.test)).chain([tr("Otherwise").to_string()]).collect(),
        Kind::Hours { .. } => vec![tr("Open").into(), tr("Closed").into()],
        Kind::Claude { .. } => vec![tr("Wants a person").into()],
        _ => Vec::new(),
    }
}

/// Nothing comes after these.
fn ends(k: &Kind) -> bool {
    matches!(k, Kind::Stop | Kind::HandOver { .. } | Kind::Jump { .. } | Kind::RunFlow { .. })
}

/// Claude's one side branch hangs beside the main way; the others split it.
fn width(steps: &[Step]) -> f32 {
    steps.iter().map(|s| fork_width(&s.kind)).fold(W, f32::max)
}

fn fork_width(k: &Kind) -> f32 {
    let b = columns(k);
    if b.is_empty() { W } else { b.iter().map(|b| b.map_or(W * 0.6, |s| width(s))).sum::<f32>() + SIDE * (b.len() - 1) as f32 }
}

/// The columns under a block. None: the plain way on (Claude finished).
fn columns(k: &Kind) -> Vec<Option<&Vec<Step>>> {
    let b = k.branches();
    if matches!(k, Kind::Claude { .. }) { std::iter::once(None).chain(b.into_iter().map(Some)).collect() } else { b.into_iter().map(Some).collect() }
}

fn height(steps: &[Step]) -> f32 {
    GAP + steps.iter().map(|s| H + GAP + fork_height(&s.kind)).sum::<f32>()
}

fn fork_height(k: &Kind) -> f32 {
    let b = columns(k);
    if b.is_empty() { 0.0 } else { FORK + b.iter().map(|b| b.map_or(0.0, |s| height(s))).fold(0.0, f32::max) }
}

// ------------------------------------------------------------ trying it

enum Line {
    Mine(String),
    Box(BoxMsg),
    Theirs(String),
    Info(Icon, String),
}

/// A pretend chat: the same machine, but nothing leaves this window.
struct Sim {
    run: Run,
    env: Env,
    log: Vec<Line>,
    input: String,
    over: bool,
}

impl Sim {
    fn new(f: &Flow, name: &str) -> Self {
        let mut env = Env { name: name.into(), hebrew: he(), saved: true, ..Env::at_now() };
        env.now = 0;
        let first = match &f.trigger {
            Trigger::Keywords { words } => words.iter().find(|w| !w.trim().is_empty()).cloned().unwrap_or_default(),
            Trigger::MissedCall | Trigger::Manual => String::new(),
            _ => tr("Hi!").to_string(),
        };
        let mut s = Self { run: Run::new(f, "try", 0), env, log: Vec::new(), input: String::new(), over: false };
        match &f.trigger {
            Trigger::MissedCall => s.log.push(Line::Info(Icon::Phone, tr("They called, and you didn't answer").into())),
            Trigger::Manual => s.log.push(Line::Info(Icon::Run, tr("You start it").into())),
            _ => {
                s.log.push(Line::Theirs(first.clone()));
                s.run.heard = first;
            }
        }
        s.go(f);
        s
    }

    fn go(&mut self, f: &Flow) {
        loop {
            match self.run.tick(f, &self.env) {
                Tick::Do(a) => {
                    let (line, got) = Self::show(a);
                    self.log.push(line);
                    self.run.done(f, got);
                }
                Tick::Until(t) => {
                    let m = ((t - self.env.now) / 60) as u32;
                    self.log.push(Line::Info(Icon::Timer, format!("{} {}", tr("Waits"), minutes_text(m))));
                    return;
                }
                Tick::Reply => return,
                Tick::Done => {
                    if !self.over {
                        self.over = true;
                        self.log.push(Line::Info(Icon::Check, tr("The flow ends here").into()));
                    }
                    return;
                }
            }
        }
    }

    fn show(a: Act) -> (Line, Got) {
        let info = |i: Icon, t: &str, x: String| (Line::Info(i, if x.is_empty() { tr(t).to_string() } else { format!("{}: {x}", tr(t)) }), Got::Nothing);
        match a {
            Act::Say(t) => (Line::Mine(t), Got::Nothing),
            Act::Choose(b) => (Line::Box(b), Got::Nothing),
            Act::File { path, caption } => info(Icon::Photo, "Sends", format!("{} {caption}", std::path::Path::new(&path).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default())),
            Act::Claude(_) => info(Icon::Sparkle, "Claude writes an answer here", String::new()),
            Act::List { list, on } => info(Icon::Tag, if on { "Adds to the list" } else { "Takes off the list" }, list),
            Act::Stage(s) => info(Icon::Board, "Moves on the board", tr(&s).to_string()),
            Act::Note(t) => info(Icon::Note, "Notes", t),
            Act::Remind { minutes, text, .. } => info(Icon::Alarm, "Reminds you", format!("{text} ({})", minutes_text(minutes))),
            Act::Notify(t) => info(Icon::Bell, "Notifies you", t),
            Act::React(e) => info(Icon::Smile, "Reacts", e),
            Act::Read => info(Icon::Check, "Marks as read", String::new()),
            Act::Http { url, .. } => (Line::Info(Icon::Web, format!("{} {url}", tr("Would ask"))), Got::Text("…".into())),
            Act::Save(k, v) => (Line::Info(Icon::Bookmark, format!("{{{k}}} = {v}")), Got::Text(v)),
            Act::Flow(_) => info(Icon::Flow, "Goes on in the other flow", String::new()),
            Act::HandOver(t) => info(Icon::Hand, "Hands the chat over to you", t),
        }
    }

    fn answer(&mut self, f: &Flow, text: &str) {
        self.log.push(Line::Theirs(text.to_string()));
        if self.run.state == State::Asked {
            match self.run.hear(f, text, &self.env) {
                Some(Act::Say(t)) => return self.log.push(Line::Mine(t)),
                Some(a) => self.log.push(Self::show(a).0),
                None => {}
            }
            self.go(f);
        } else if self.run.ends_on_reply(f) {
            self.over = true;
            self.run.at = None;
            self.log.push(Line::Info(Icon::Check, tr("They answered, so the flow ends").into()));
        } else {
            self.run.heard = text.to_string();
        }
    }
}

// ------------------------------------------------------------ ready-made flows

fn st(kind: Kind) -> Step {
    Step { id: 0, kind }
}
fn msg(t: &str) -> Step {
    st(Kind::Message { text: tr(t).into() })
}
fn ask(q: &str, save: &str, check: Check) -> Step {
    st(Kind::Ask { question: tr(q).into(), save: tr(save).into(), check, again: String::new() })
}
fn notify(t: &str) -> Step {
    st(Kind::Notify { text: tr(t).into() })
}
fn over(t: &str) -> Step {
    st(Kind::HandOver { text: tr(t).into() })
}
fn stage(s: &str) -> Step {
    st(Kind::Stage { stage: s.into() })
}
fn menu(title: &str, body: &str, save: &str, ways: Vec<(&str, Vec<Step>)>, other: Vec<Step>) -> Step {
    st(Kind::Menu {
        title: tr(title).into(),
        body: tr(body).into(),
        footer: String::new(),
        style: BoxStyle::Poll,
        ways: ways.into_iter().map(|(t, steps)| Way { text: tr(t).into(), steps }).collect(),
        again: tr("Please choose one of the options.").into(),
        other,
        save: if save.is_empty() { String::new() } else { tr(save).into() },
    })
}
fn words(w: &[&str]) -> Trigger {
    Trigger::Keywords { words: w.iter().map(|w| w.to_string()).collect() }
}

const TEMPLATES: [(&str, Icon, &str); 9] = [
    ("Welcome menu", Icon::Options, "Greets new people and sends each one the right way"),
    ("Book an appointment", Icon::Calendar, "Asks for a day and a time, then tells you"),
    ("Collect details", Icon::Person, "Name, email and what they need, straight to your board"),
    ("Closed: take a message", Icon::Clock, "Answers outside opening hours and keeps their message"),
    ("Claude answers questions", Icon::Sparkle, "AI help from your own text, and you when it's needed"),
    ("Missed call", Icon::Phone, "Writes to people whose call you missed"),
    ("Follow up", Icon::Timer, "Two friendly nudges, until they answer"),
    ("Order status", Icon::Web, "Looks an order up in your own system"),
    ("Ask for feedback", Icon::Star, "Good marks get a thank you, bad ones reach you"),
];

fn template(i: usize) -> Flow {
    let mut f = Flow { name: tr(TEMPLATES[i].0).into(), ..Default::default() };
    f.steps = match i {
        0 => {
            f.trigger = Trigger::First { days: 14 };
            vec![menu("{greeting} {name}, how can we help?", "Choose one and we'll take it from there.", "topic", vec![
                ("Prices", vec![msg("Our prices: …")]),
                ("Opening hours", vec![msg("We're open Sunday to Thursday, 9:00–18:00.")]),
                ("Talk to a person", vec![msg("Of course. We'll be with you soon."), over("{name} wants to talk")]),
            ], vec![over("{message}")]), msg("Anything else? Just write here.")]
        }
        1 => {
            f.trigger = words(&["book", "appointment", "תור", "לקבוע"]);
            vec![
                msg("Happy to book you in, {name}!"),
                ask("Which day suits you? For example 24/12", "day", Check::Date),
                menu("What time of day?", "", "time", vec![("Morning", vec![]), ("Noon", vec![]), ("Evening", vec![])], vec![]),
                msg("Thanks! You asked for {day}, {time}. We'll confirm shortly."),
                stage("New"),
                notify("Appointment: {day}, {time}"),
            ]
        }
        2 => {
            f.trigger = words(&["info", "details", "פרטים", "מידע"]);
            vec![
                ask("Gladly! What's your full name?", "name", Check::Text),
                ask("Thanks {name}. What's your email?", "email", Check::Email),
                ask("What do you need?", "need", Check::Text),
                msg("Got it, {name}. We'll get back to you today."),
                stage("New"),
                notify("New: {name}, {email}. {need}"),
            ]
        }
        3 => vec![st(Kind::Hours { from: 9, to: 18, days: vec![0, 1, 2, 3, 4], open: vec![st(Kind::Stop)], closed: vec![
            ask("Hi {name}, we're closed right now. Leave a message and we'll answer when we open.", "message left", Check::Text),
            msg("Thank you, we got it."),
            st(Kind::Note { text: "{message}".into() }),
            notify("Message left: {message}"),
        ] })],
        4 => vec![
            st(Kind::Claude { instructions: tr("Answer questions about my business. Use only these facts:\n• Opening hours: …\n• Address: …\n• Prices: …\nIf the answer isn't here, a person takes over.").into(), turns: 6, person: vec![msg("Let me get someone for you."), over("{message}")] }),
        ],
        5 => {
            f.trigger = Trigger::MissedCall;
            vec![
                msg("Hi {name}, sorry I missed your call."),
                menu("How would you like to go on?", "", "", vec![
                    ("Call me back", vec![msg("I'll call you as soon as I can."), st(Kind::Remind { minutes: 60, text: tr("Call {name} back").into(), unless_reply: false })]),
                    ("I'll write here", vec![msg("Great, go ahead.")]),
                ], vec![]),
            ]
        }
        6 => {
            f.trigger = Trigger::Manual;
            f.again_hours = 0;
            let wait = |d: u32| st(Kind::Wait { minutes: d * 1440, stop_if_reply: true });
            vec![stage("Waiting for them"), wait(2), msg("Hi {name}, just checking you saw my last message."), wait(4), msg("Hi {name}, should I keep this open for you?"), wait(3), notify("{name} didn't answer the follow-ups")]
        }
        7 => {
            f.trigger = words(&["order", "הזמנה", "משלוח"]);
            f.again_hours = 0;
            vec![
                ask("What's your order number?", "order", Check::Number),
                st(Kind::Http { url: "https://example.com/orders?id={order}".replace("order}", &format!("{}}}", tr("order"))), body: String::new(), save: tr("state").into(), part: "status".into() }),
                st(Kind::If { cases: vec![Case { test: Test::Answer { name: tr("state").into(), op: "filled".into(), value: String::new() }, steps: vec![msg("Your order {order} is: {state}")] }], other: vec![msg("I couldn't find that order. Someone will check it for you."), over("Order {order} not found")] }),
            ]
        }
        _ => {
            f.trigger = Trigger::Manual;
            f.again_hours = 0;
            vec![menu("How was it, {name}?", "Your answer helps us improve.", "mark", vec![
                ("Great 😀", vec![msg("So happy to hear! A short review helps us a lot: …")]),
                ("Okay 🙂", vec![ask("Thanks! What could be better?", "feedback", Check::Text), msg("Thank you, we'll work on it.")]),
                ("Not good 🙁", vec![ask("We're sorry. What went wrong?", "feedback", Check::Text), msg("Thank you for telling us. We'll be in touch."), over("Bad feedback: {feedback}")]),
            ], vec![])]
        }
    };
    f.fix_ids();
    f
}

/// For dev shots.
pub(super) fn demo_flow(i: usize) -> Flow {
    template(i)
}

fn trigger_text(f: &Flow) -> String {
    match &f.trigger {
        Trigger::Any => tr("Any message").into(),
        Trigger::Keywords { words } => format!("{} {}", tr("They write"), words.join(", ")),
        Trigger::First { days: 0 } => tr("Their first message ever").into(),
        Trigger::First { days } => format!("{} {days} {}", tr("First message, or after"), tr("quiet days")),
        Trigger::MissedCall => tr("A missed call").into(),
        Trigger::Manual => tr("When I start it").into(),
    }
}

fn number(ui: &mut egui::Ui, v: &mut u32, range: std::ops::RangeInclusive<u32>, suffix: &str) {
    ui.add(egui::DragValue::new(v).range(range).suffix(suffix));
}

/// Minutes as a number and a unit.
fn duration(ui: &mut egui::Ui, m: &mut u32) {
    let unit = if *m >= 1440 && *m % 1440 == 0 { 1440 } else if *m >= 60 && *m % 60 == 0 { 60 } else { 1 };
    let mut n = *m / unit;
    hrow(ui, |ui| {
        number(ui, &mut n, 1..=999, "");
        for (u, t) in [(1, "minutes"), (60, "hours"), (1440, "days")] {
            if chip(ui, tr(t), unit == u).clicked() {
                *m = n.max(1) * u;
                return;
            }
        }
        if n != *m / unit {
            *m = n.max(1) * unit;
        }
    });
}

fn word_list(ui: &mut egui::Ui, words: &mut Vec<String>, id: Id) {
    let mut t = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| words.join(", "));
    if t.split(',').map(str::trim).filter(|w| !w.is_empty()).ne(words.iter().map(String::as_str)) {
        t = words.join(", ");
    }
    if text_field(ui, &mut t, tr("e.g. price, hours, address"), id).changed() {
        *words = t.split(',').map(|w| w.trim().to_string()).filter(|w| !w.is_empty()).collect();
    }
    ui.data_mut(|d| d.insert_temp(id, t));
}

impl KestrelApp {
    // -------------------------------------------------------- the list of flows

    pub(super) fn flows_page(&mut self, ui: &mut egui::Ui) {
        let flows = self.core.flows.get().flows.clone();
        let runs = self.core.runs.get().clone();
        section_title(ui, tr("Flows"));
        para(ui, tr("Build a conversation out of blocks: greet people, offer options, ask questions, let Claude answer, and get told when it's your turn. No code."), 13.5, MUTED());
        ui.add_space(8.0);
        let mode = self.core.cfg().agent_mode;
        if flows.iter().any(|f| f.enabled && !f.trusted) && mode != AgentMode::FullControl {
            para(ui, if mode == AgentMode::Approve { tr("Agents need your approval to send, so a flow's messages wait for you in the chat. To let one flow send by itself, open it and turn that on at its start.") } else { tr("Agents are read only, so flows can't send. To let one flow send by itself, open it and turn that on at its start.") }, 12.5, MUTED());
            ui.add_space(6.0);
        }
        let mut open = None;
        let mut change: Option<Box<dyn FnOnce(&mut crate::flowrun::Flows)>> = None;
        for f in &flows {
            let bad = !f.problems().is_empty();
            let (started, _) = runs.count.get(&f.id).copied().unwrap_or_default();
            let live = runs.runs.values().filter(|r| r.flow == f.id).count();
            // the words that start it come last: Hebrew ones would turn what follows around
            let mut sub = format!("{} {}", f.count(), tr("blocks"));
            if started > 0 {
                sub += &format!(" · {} {started}×", tr("started"));
            }
            if live > 0 {
                sub += &format!(" · {} {live}", tr("running now:"));
            }
            sub += &format!(" · {}", trigger_text(f));
            if bad {
                sub = format!("{} · {sub}", tr("Not finished"));
            }
            let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 62.0), Sense::click());
            let over = row_hot(ui, resp.id, r);
            let p = ui.painter();
            p.rect(r, 12, if over { HOVER() } else { SURFACE() }, Stroke::new(1.0, LINE()), egui::StrokeKind::Inside);
            let mx = |x: f32| if he() { r.left() + r.right() - x } else { x };
            paint_icon(p, Icon::Flow, Rect::from_center_size(Pos2::new(mx(r.left() + 28.0), r.center().y), Vec2::splat(20.0)), if f.enabled { ACCENT() } else { MUTED() });
            let put = |g: Arc<Galley>, y: f32, c: Color32| p.galley(Pos2::new(if he() { r.right() - 54.0 - g.size().x } else { r.left() + 54.0 }, y), g, c);
            put(truncated(p, &f.name, FontId::proportional(15.0), TEXT(), r.width() - 170.0), r.top() + 11.0, TEXT());
            put(truncated(p, &sub, FontId::proportional(12.5), if bad { DANGER } else { MUTED() }, r.width() - 170.0), r.top() + 34.0, MUTED());
            let sw = Rect::from_center_size(Pos2::new(mx(r.right() - 74.0), r.center().y), Vec2::new(38.0, 22.0));
            let id = f.id;
            if f.trigger != Trigger::Manual && switch(ui, sw, resp.id.with("on"), f.enabled) {
                if bad && !f.enabled {
                    open = Some(f.clone());
                    self.notify(tr("Finish the flow first: the red marks show what's missing."));
                } else {
                    let on = !f.enabled;
                    change = Some(Box::new(move |d| d.flows.iter_mut().filter(|f| f.id == id).for_each(|f| f.enabled = on)));
                }
            }
            row_menu(ui, &resp, Pos2::new(mx(r.right() - 26.0), r.center().y), |ui| {
                ui.set_min_width(170.0);
                if menu_icon(ui, Icon::Pen, tr("Edit")).clicked() {
                    open = Some(f.clone());
                    ui.close();
                }
                if menu_icon(ui, Icon::Copy, tr("Duplicate")).clicked() {
                    let mut c = f.clone();
                    c.id = 0;
                    c.enabled = false;
                    c.name = format!("{} 2", c.name);
                    change = Some(Box::new(move |d| { d.put(c); }));
                    ui.close();
                }
                if live > 0 && menu_icon(ui, Icon::Close, tr("Stop where it's running")).clicked() {
                    self.core.runs.change(|r| r.runs.retain(|_, x| x.flow != id));
                    ui.close();
                }
                if menu_icon(ui, Icon::Trash, tr("Delete")).clicked() {
                    self.core.runs.change(|r| r.runs.retain(|_, x| x.flow != id));
                    change = Some(Box::new(move |d| d.flows.retain(|f| f.id != id)));
                    ui.close();
                }
            });
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                open = Some(f.clone());
            }
            ui.add_space(8.0);
        }
        if let Some(c) = change {
            self.core.flows.change(c);
        }
        ui.add_space(4.0);
        if primary_button(ui, tr("New flow")).clicked() {
            open = Some(Flow { name: tr("New flow").into(), ..Default::default() });
        }
        ui.add_space(20.0);
        section_title(ui, tr("Ready-made flows"));
        let full = ui.available_width();
        let cols = if full > 640.0 { 3 } else { 2 };
        let w = ((full - 10.0 * (cols - 1) as f32) / cols as f32).floor();
        for row in (0..TEMPLATES.len()).collect::<Vec<_>>().chunks(cols) {
            hrow_top(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                for i in row {
                    let (name, icon, about) = TEMPLATES[*i];
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 92.0), Sense::click());
                    let p = ui.painter();
                    p.rect(r, 12, if resp.hovered() { HOVER() } else { SURFACE() }, Stroke::new(1.0, if resp.hovered() { ACCENT() } else { LINE() }), egui::StrokeKind::Inside);
                    let mx = |x: f32| if he() { r.left() + r.right() - x } else { x };
                    paint_icon(p, icon, Rect::from_center_size(Pos2::new(mx(r.left() + 22.0), r.top() + 22.0), Vec2::splat(17.0)), ACCENT());
                    let g = truncated(p, tr(name), FontId::proportional(14.0), TEXT(), w - 54.0);
                    p.galley(Pos2::new(if he() { r.right() - 40.0 - g.size().x } else { r.left() + 40.0 }, r.top() + 13.0), g, TEXT());
                    let g = rtl_galley(p, tr(about), FontId::proportional(12.5), MUTED(), w - 26.0, false);
                    p.galley(Pos2::new(if he() { r.right() - 13.0 - g.rect.right() } else { r.left() + 13.0 }, r.top() + 42.0), g, MUTED());
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        open = Some(template(*i));
                    }
                }
            });
            ui.add_space(6.0);
        }
        if let Some(f) = open {
            self.tools.flow = Some(Editor::new(f));
        }
    }

    // -------------------------------------------------------- the editor

    /// The whole page while a flow is open.
    pub(super) fn flow_editor(&mut self, ui: &mut egui::Ui) {
        let Some(mut e) = self.tools.flow.take() else { return };
        let mut close = false;
        egui::Panel::top("flow_top").show_separator_line(false).frame(Frame::new().fill(SURFACE()).inner_margin(Margin::symmetric(14, 9))).show(ui, |ui| {
            hrow(ui, |ui| {
                close = icon_button(ui, Icon::Back, tr("Back to all flows")).clicked();
                ui.allocate_ui_with_layout(Vec2::new(240.0, 34.0), col_layout(), |ui| text_field(ui, &mut e.flow.name, tr("Name"), uid("flow_name")));
                let bad = e.flow.problems();
                if e.flow.trigger != Trigger::Manual {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(44.0, 24.0), Sense::hover());
                    if switch(ui, r, uid("flow_on"), e.flow.enabled) && (bad.is_empty() || e.flow.enabled) {
                        e.flow.enabled = !e.flow.enabled;
                    }
                    label(ui, tr(if e.flow.enabled && bad.is_empty() { "On" } else { "Off" }), 13.5, if e.flow.enabled && bad.is_empty() { ACCENT() } else { MUTED() });
                }
                farrow(ui, |ui| {
                    if primary_button(ui, tr("Try it")).tip(tr("A pretend chat. Nothing is sent.")).clicked() {
                        e.pane = Pane::Try;
                        e.sim = None;
                    }
                    if !e.undo.is_empty() && icon_button(ui, Icon::Undo, tr("Undo")).clicked() {
                        if let Some(f) = e.undo.pop() {
                            e.flow = f;
                            e.pane = Pane::Start;
                        }
                    }
                    if let Some((id, what)) = bad.first() {
                        let t = format!("{} {}", bad.len(), tr(if bad.len() == 1 { "thing to finish" } else { "things to finish" }));
                        let g = gal(ui, &t, 13.0, DANGER);
                        if ui.add(egui::Button::new(g).fill(Color32::TRANSPARENT)).tip(tr(what)).clicked() {
                            e.pane = if *id == 0 { Pane::Start } else { Pane::Block(*id) };
                            e.show = Some(*id);
                        }
                    }
                });
            });
        });
        let side = if he() { egui::Panel::left("flow_side") } else { egui::Panel::right("flow_side") };
        side.resizable(false).exact_size(350.0).frame(Frame::new().fill(SURFACE())).show(ui, |ui| {
            let ui = &mut fixed_child(ui);
            match e.pane {
                Pane::Try => self.try_pane(ui, &mut e),
                _ => {
                    ScrollArea::vertical().id_salt(("flow_pane", match e.pane { Pane::Block(i) => i, _ => 0 })).auto_shrink([false, false]).show(ui, |ui| {
                        Frame::new().inner_margin(Margin::symmetric(18, 16)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.with_layout(col_layout(), |ui| match e.pane {
                                Pane::Add(spot) => self.add_pane(ui, &mut e, spot),
                                Pane::Block(id) => self.block_pane(ui, &mut e, id),
                                _ => self.start_pane(ui, &mut e),
                            });
                        });
                    });
                }
            }
        });
        let mut acts = Vec::new();
        egui::CentralPanel::no_frame().frame(Frame::new().fill(BG())).show(ui, |ui| self.canvas(ui, &mut e, &mut acts));
        for a in acts {
            self.flow_act(&mut e, a);
        }
        if !matches!(e.pane, Pane::Try) && ui.input(|i| i.key_pressed(Key::Delete)) && ui.memory(|m| m.focused().is_none()) {
            if let Pane::Block(id) = e.pane {
                self.flow_act(&mut e, Do::Delete(id));
            }
        }
        // saved by itself, shortly after you stop changing it
        if e.flow != e.stored && e.changed.is_none() {
            e.changed = Some(Instant::now());
            ui.ctx().request_repaint_after(Duration::from_millis(800));
        }
        if close || e.changed.is_some_and(|t| t.elapsed() > Duration::from_millis(700)) {
            if e.flow != e.stored && e.flow.count() > 0 {
                e.flow.fix_ids();
                e.flow.id = self.core.flows.change(|d| d.put(e.flow.clone()));
                e.stored = e.flow.clone();
            }
            e.changed = None;
        }
        if !close {
            self.tools.flow = Some(e);
        }
    }

    fn flow_act(&mut self, e: &mut Editor, a: Do) {
        match a {
            Do::Pane(p) => e.pane = p,
            Do::Delete(id) => {
                e.remember();
                if let Some((list, i)) = place(&mut e.flow.steps, id) {
                    list.remove(i);
                }
                e.pane = Pane::Start;
            }
            Do::Copy(id) => {
                e.remember();
                if let Some((list, i)) = place(&mut e.flow.steps, id) {
                    let mut c = list[i].clone();
                    // new ids for the copy and everything in it
                    clear_ids(&mut c);
                    list.insert(i + 1, c);
                }
                e.flow.fix_ids();
            }
            Do::Move(id, spot) => {
                let mut f = e.flow.clone();
                if move_step(&mut f, id, spot) {
                    e.remember();
                    e.flow = f;
                    e.pane = Pane::Block(id);
                }
            }
        }
    }

    // -------------------------------------------------------- the canvas

    fn canvas(&mut self, ui: &mut egui::Ui, e: &mut Editor, acts: &mut Vec<Do>) {
        let flows: Vec<(u64, String)> = self.core.flows.get().flows.iter().map(|f| (f.id, f.name.clone())).collect();
        let bad = e.flow.problems();
        let live = e.sim.as_ref().filter(|_| e.pane == Pane::Try).and_then(|s| s.run.at);
        let view = ui.available_size();
        let whole = width(&e.flow.steps) + 60.0;
        if e.zoom == 0.0 {
            e.zoom = (view.x / whole).clamp(0.7, 1.0);
        }
        let before = e.zoom;
        if ui.rect_contains_pointer(ui.available_rect_before_wrap()) {
            e.zoom *= ui.input(|i| i.zoom_delta()); // Ctrl and the wheel, or a pinch
        }
        // the buttons are drawn last, on top of the canvas
        let corner = ui.available_rect_before_wrap();
        self.zoom_buttons(ui, e, corner, view.x / whole);
        e.zoom = e.zoom.clamp(0.4, 1.5);
        e.centre |= before != e.zoom;
        let k = e.zoom;
        let size = Vec2::new((whole * k).max(view.x), ((height(&e.flow.steps) + H + 70.0) * k + 20.0).max(view.y));
        let mut scroll = ScrollArea::both().id_salt("flow_canvas").auto_shrink([false, false]).scroll_source(egui::scroll_area::ScrollSource::ALL);
        if std::mem::take(&mut e.centre) {
            scroll = scroll.horizontal_scroll_offset((size.x - view.x) / 2.0);
        }
        scroll.show(ui, |ui| {
            let (area, _) = ui.allocate_exact_size(size, Sense::hover());
            // a quiet grid of dots
            let clip = ui.clip_rect();
            let (mut y, step) = (area.top() + ((clip.top() - area.top()) / 26.0).floor() * 26.0, 26.0);
            while y < clip.bottom() {
                let mut x = area.left() + ((clip.left() - area.left()) / step).floor() * step;
                while x < clip.right() {
                    ui.painter().circle_filled(Pos2::new(x, y), 1.0, LINE());
                    x += step;
                }
                y += step;
            }
            let cx = area.center().x;
            let top = area.top() + 24.0;
            // the start
            let r = Rect::from_center_size(Pos2::new(cx, top + H * k / 2.0), Vec2::new(W, H) * k);
            let resp = ui.interact(r, uid("flow_start"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            let why = bad.iter().find(|b| b.0 == 0).map(|b| b.1);
            card_face(ui, r, Icon::Bolt, tr("Starts with"), &trigger_text(&e.flow), e.pane == Pane::Start, resp.hovered(), why, true, k);
            if resp.clicked() {
                acts.push(Do::Pane(Pane::Start));
            }
            let mut c = Canvas { k, flows: &flows, all: &e.flow.steps, bad: &bad, pane: e.pane, live, show: e.show.take(), acts };
            c.list(ui, cx, r.bottom(), &e.flow.steps, 0, 0);
        });
    }

    fn zoom_buttons(&mut self, ui: &mut egui::Ui, e: &mut Editor, corner: Rect, fit: f32) {
        let at = if he() { corner.right_bottom() + Vec2::new(-14.0, -14.0) } else { corner.left_bottom() + Vec2::new(14.0, -14.0) };
        let pivot = if he() { Align2::RIGHT_BOTTOM } else { Align2::LEFT_BOTTOM };
        egui::Area::new(uid("flow_zoom")).order(egui::Order::Middle).pivot(pivot).fixed_pos(at).show(ui.ctx(), |ui| {
            Frame::new().fill(SURFACE()).stroke(Stroke::new(1.0, LINE())).corner_radius(10).inner_margin(Margin::symmetric(4, 2)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let now = e.zoom;
                    let mut step = |ui: &mut egui::Ui, t: &str, tip: &str, to: f32| {
                        let g = line_galley(ui.painter(), t, FontId::proportional(13.5), TEXT());
                        if ui.add(egui::Button::new(g).fill(Color32::TRANSPARENT).min_size(Vec2::new(30.0, 26.0))).tip(tip).clicked() {
                            e.zoom = to;
                        }
                    };
                    step(ui, "−", tr("Smaller   (Ctrl + wheel)"), now / 1.2);
                    step(ui, tr("Fit"), tr("Show all of it"), fit.min(1.0));
                    step(ui, "+", tr("Bigger   (Ctrl + wheel)"), now * 1.2);
                });
            });
        });
    }

    // -------------------------------------------------------- the side panel

    fn add_pane(&mut self, ui: &mut egui::Ui, e: &mut Editor, spot: Spot) {
        label(ui, tr("Add a block"), 17.0, TEXT());
        ui.add_space(6.0);
        for (group, kinds) in palette() {
            ui.add_space(6.0);
            label(ui, tr(group), 12.5, ACCENT());
            for (kind, icon, name, about) in kinds {
                let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 46.0), Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(r, 10, HOVER());
                }
                let p = ui.painter();
                let mx = |x: f32| if he() { r.left() + r.right() - x } else { x };
                paint_icon(p, icon, Rect::from_center_size(Pos2::new(mx(r.left() + 19.0), r.center().y), Vec2::splat(18.0)), ACCENT());
                for (t, y, s, c) in [(tr(name), 5.0, 14.0, TEXT()), (tr(about), 25.0, 12.0, MUTED())] {
                    let g = truncated(p, t, FontId::proportional(s), c, r.width() - 46.0);
                    p.galley(Pos2::new(if he() { r.right() - 40.0 - g.size().x } else { r.left() + 40.0 }, r.top() + y), g, c);
                }
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    e.remember();
                    let mut top = 0;
                    walk(&e.flow.steps, &mut |s| top = top.max(s.id));
                    if let Some(l) = branch(&mut e.flow, spot) {
                        l.insert(spot.at.min(l.len()), Step { id: top + 1, kind });
                        e.pane = Pane::Block(top + 1);
                    }
                    return;
                }
            }
        }
    }

    fn start_pane(&mut self, ui: &mut egui::Ui, e: &mut Editor) {
        let f = &mut e.flow;
        label(ui, tr("When it starts"), 17.0, TEXT());
        ui.add_space(8.0);
        let is = |t: &Trigger| std::mem::discriminant(t) == std::mem::discriminant(&f.trigger);
        let mut pick = None;
        for (t, name) in [
            (Trigger::Any, "Any message"),
            (Trigger::Keywords { words: Vec::new() }, "A message with certain words"),
            (Trigger::First { days: 14 }, "Their first message"),
            (Trigger::MissedCall, "A missed call"),
            (Trigger::Manual, "Only when I start it"),
        ] {
            let on = is(&t);
            if radio_row(ui, tr(name), on) && !on {
                pick = Some(t);
            }
        }
        if let Some(t) = pick {
            f.trigger = t;
            e.words.clear();
        }
        ui.add_space(6.0);
        match &mut f.trigger {
            Trigger::Keywords { words } => {
                if text_field(ui, &mut e.words, tr("e.g. price, hours, address"), uid("flow_words")).changed() {
                    *words = e.words.split(',').map(|w| w.trim().to_string()).filter(|w| !w.is_empty()).collect();
                }
                para(ui, tr("Separate the words with commas. One of them is enough."), 12.0, MUTED());
            }
            Trigger::First { days } => {
                let mut again = *days > 0;
                if toggle_row(ui, tr("Also after they were quiet for a while"), &mut again) {
                    *days = if again { 14 } else { 0 };
                }
                if *days > 0 {
                    hrow(ui, |ui| {
                        number(ui, days, 1..=365, "");
                        label(ui, tr("days"), 13.5, TEXT());
                    });
                }
            }
            Trigger::Manual => {
                para(ui, tr("Start it from a chat: the note button at the top, then Start a flow. Agents can start it too."), 12.5, MUTED());
            }
            _ => {}
        }
        if f.trigger != Trigger::Manual {
            ui.add_space(12.0);
            label(ui, tr("Where"), 13.0, MUTED());
            wrap_row(ui, |ui| {
                for (v, t) in [("private", "Private chats"), ("all", "Groups too"), ("chats", "Only chosen chats")] {
                    if chip(ui, tr(t), f.scope == v).clicked() {
                        f.scope = v.into();
                    }
                }
            });
            if f.scope == "chats" {
                self.chat_picker(ui, &mut f.chats);
            }
            ui.add_space(12.0);
            label(ui, tr("The same chat can start it again"), 13.0, MUTED());
            wrap_row(ui, |ui| {
                for (h, t) in [(0, "Every time"), (12, "After 12 hours"), (24 * 7, "After a week"), (ONCE, "Never")] {
                    if chip(ui, tr(t), f.again_hours == h).clicked() {
                        f.again_hours = h;
                    }
                }
            });
        }
        ui.add_space(12.0);
        toggle_row(ui, tr("Stop when I answer the chat myself"), &mut f.stop_on_me);
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(6.0);
        let mode = self.core.cfg().agent_mode;
        toggle_row(ui, tr("Send without asking me"), &mut f.trusted);
        let note = match (f.trusted, mode) {
            (true, _) => "Its messages go out right away, also when agents need your approval.",
            (false, AgentMode::FullControl) => "Agents have full control, so its messages go out right away.",
            (false, AgentMode::Approve) => "Each message waits in the chat for your approval. Message boxes go as numbered lists, and files can't be sent.",
            (false, AgentMode::ReadOnly) => "Agents are read only, so this flow can't send anything.",
        };
        para(ui, tr(note), 12.0, MUTED());
        ui.add_space(8.0);
        para(ui, tr("It always stops when they write \"stop\", and after a day without an answer."), 12.0, MUTED());
    }

    fn chat_picker(&mut self, ui: &mut egui::Ui, chats: &mut Vec<String>) {
        let mut gone = None;
        for (i, j) in chats.iter().enumerate() {
            hrow(ui, |ui| {
                label(ui, &self.core.display_name(j), 13.5, TEXT());
                farrow(ui, |ui| {
                    if icon_button(ui, Icon::Close, tr("Remove")).clicked() {
                        gone = Some(i);
                    }
                });
            });
        }
        if let Some(i) = gone {
            chats.remove(i);
        }
        let b = btn(ui, &format!("+ {}", tr("Add a chat")));
        menu_of(&b).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            ui.set_width(250.0);
            let id = uid("flow_chat_q");
            let mut q = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_default();
            super::extra::search_field(ui, &mut q, tr("Search"));
            ScrollArea::vertical().max_height(260.0).min_scrolled_height(200.0).show(ui, |ui| {
                for c in self.core.store.list_chats_ext(&q, false, false, None, 40).unwrap_or_default() {
                    if !chats.contains(&c.jid) && !c.locked && menu_icon(ui, if c.is_group { Icon::Community } else { Icon::Person }, &c.name).clicked() {
                        chats.push(c.jid);
                    }
                }
            });
            ui.data_mut(|d| d.insert_temp(id, q));
        });
    }

    fn block_pane(&mut self, ui: &mut egui::Ui, e: &mut Editor, id: u64) {
        let answers = e.flow.answers();
        let flows: Vec<(u64, String)> = self.core.flows.get().flows.iter().filter(|f| f.id != e.flow.id).map(|f| (f.id, f.name.clone())).collect();
        // every other block, for "go to"
        let mut others: Vec<(u64, Icon, String)> = Vec::new();
        walk(&e.flow.steps, &mut |s| {
            if s.id != id {
                let (i, n, t) = face_short(&s.kind);
                others.push((s.id, i, if t.is_empty() { tr(n).to_string() } else { format!("{}: {t}", tr(n)) }));
            }
        });
        let why = e.flow.problems().into_iter().find(|p| p.0 == id).map(|p| p.1);
        let Some((list, at)) = place(&mut e.flow.steps, id) else {
            e.pane = Pane::Start;
            return;
        };
        let step = &mut list[at];
        let (icon, name, _) = face_short(&step.kind);
        let mut act = None;
        hrow(ui, |ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
            paint_icon(ui.painter(), icon, r, ACCENT());
            label(ui, tr(name), 17.0, TEXT());
            farrow(ui, |ui| {
                if icon_button(ui, Icon::Trash, tr("Delete   (Del)")).clicked() {
                    act = Some(Do::Delete(id));
                }
                if icon_button(ui, Icon::Copy, tr("Duplicate")).clicked() {
                    act = Some(Do::Copy(id));
                }
            });
        });
        ui.add_space(8.0);
        self.kind_fields(ui, &mut step.kind, id, &answers, &flows, &others);
        if let Some(w) = why {
            ui.add_space(8.0);
            para(ui, tr(w), 12.5, DANGER);
        }
        if let Some(a) = act {
            self.flow_act(e, a);
        }
    }

    fn kind_fields(&mut self, ui: &mut egui::Ui, kind: &mut Kind, id: u64, answers: &[String], flows: &[(u64, String)], others: &[(u64, Icon, String)]) {
        let key = |s: &'static str| uid(("block", id, s));
        let small = |ui: &mut egui::Ui, t: &str| {
            ui.add_space(8.0);
            label(ui, tr(t), 12.5, MUTED());
        };
        let long = |ui: &mut egui::Ui, v: &mut String, hint: &str, rows: usize| {
            let r = text_area(ui, v, tr(hint), rows, f32::INFINITY);
            ui.add_space(4.0);
            field_chips(ui, v, r.id, answers);
        };
        match kind {
            Kind::Message { text } => {
                long(ui, text, "What to send", 5);
                let quick = self.core.desk.get().quick.clone();
                if !quick.is_empty() {
                    ui.add_space(8.0);
                    let b = btn(ui, tr("Use a quick reply…"));
                    menu_of(&b).show(|ui| {
                        for q in &quick {
                            if menu_icon(ui, Icon::Bolt, &format!("/{}", q.shortcut)).clicked() {
                                *text = q.text.clone();
                            }
                        }
                    });
                }
            }
            Kind::Menu { title, body, footer, style, ways, again, save, .. } => {
                let saved = self.core.desk.get().boxes.clone();
                if !saved.is_empty() {
                    let b = btn(ui, tr("Use a saved box…"));
                    menu_of(&b).show(|ui| {
                        for s in &saved {
                            if menu_icon(ui, Icon::Boxes, &s.name).clicked() {
                                (*title, *body, *footer, *style) = (s.title.clone(), s.body.clone(), s.footer.clone(), s.style);
                                let picks = s.picks();
                                // branches you already built stay where they are
                                ways.resize_with(picks.len().max(ways.iter().rposition(|w| !w.steps.is_empty()).map_or(0, |i| i + 1)), Way::default);
                                ways.iter_mut().zip(picks).for_each(|(w, p)| w.text = p);
                            }
                        }
                    });
                    ui.add_space(6.0);
                }
                text_field(ui, title, tr("Title (optional)"), key("title"));
                ui.add_space(6.0);
                long(ui, body, "Text", 3);
                small(ui, "Options, each with its own way on");
                let max = BoxMsg::limit(*style);
                let mut gone = None;
                let width = ui.available_width() - 44.0;
                for (i, w) in ways.iter_mut().enumerate() {
                    hrow(ui, |ui| {
                        ui.allocate_ui_with_layout(Vec2::new(width, 34.0), col_layout(), |ui| text_field(ui, &mut w.text, tr("Option"), uid(("way", id, i))));
                        let tip = if w.steps.is_empty() { tr("Remove") } else { tr("Remove, with the blocks under it") };
                        if icon_button(ui, Icon::Close, tip).clicked() {
                            gone = Some(i);
                        }
                    });
                }
                if let Some(i) = gone {
                    ways.remove(i);
                }
                if ways.len() < max && btn(ui, &format!("+ {}", tr("Add option"))).clicked() {
                    ways.push(Way::default());
                }
                ui.add_space(6.0);
                text_field(ui, footer, tr("Small print (optional)"), key("foot"));
                small(ui, "How the options are sent");
                wrap_row(ui, |ui| {
                    for (s, n) in [(BoxStyle::Poll, "Tap to choose"), (BoxStyle::Numbers, "Numbered list"), (BoxStyle::Buttons, "Business buttons")] {
                        if (s != BoxStyle::Buttons || self.core.cfg().biz_buttons || *style == s) && chip(ui, tr(n), *style == s).clicked() {
                            *style = s;
                        }
                    }
                });
                small(ui, "When the answer isn't one of them, say once");
                text_field(ui, again, tr("Please choose one of the options."), key("again"));
                small(ui, "Keep the choice as (optional)");
                text_field(ui, save, tr("e.g. topic"), key("save"));
                ui.add_space(12.0);
                label(ui, tr("Preview"), 12.5, MUTED());
                Frame::new().fill(BG()).corner_radius(10).inner_margin(Margin::same(10)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let w = ui.available_width() - 24.0;
                    let b = BoxMsg { title: title.clone(), body: body.clone(), footer: footer.clone(), options: ways.iter().map(|w| w.text.clone()).collect(), style: *style, ..Default::default() };
                    ui.with_layout(col_layout(), |ui| box_preview(ui, &b, w));
                });
            }
            Kind::Ask { question, save, check, again } => {
                long(ui, question, "What to ask", 3);
                small(ui, "Keep the answer as");
                text_field(ui, save, tr("e.g. email"), key("save"));
                if !save.trim().is_empty() {
                    para(ui, &format!("{} {{{}}}", tr("In later blocks, write"), save.trim()), 12.0, MUTED());
                }
                small(ui, "The answer must be");
                wrap_row(ui, |ui| {
                    for (c, t) in [(Check::Text, "Anything"), (Check::Number, "A number"), (Check::Email, "An email"), (Check::Phone, "A phone number"), (Check::Date, "A date"), (Check::YesNo, "Yes or no")] {
                        if chip(ui, tr(t), *check == c).clicked() {
                            *check = c;
                        }
                    }
                });
                if *check != Check::Text {
                    small(ui, "If it isn't, say (up to twice)");
                    text_field(ui, again, check.hint(he()), key("again"));
                }
            }
            Kind::File { path, caption } => {
                if btn(ui, tr(if path.is_empty() { "Choose a file…" } else { "Choose another…" })).clicked() {
                    if let Some(f) = rfd::FileDialog::new().pick_file() {
                        *path = f.to_string_lossy().into_owned();
                    }
                }
                if !path.is_empty() {
                    para(ui, path, 12.5, MUTED());
                }
                small(ui, "Caption (optional)");
                long(ui, caption, "", 2);
            }
            Kind::Claude { instructions, turns, .. } => {
                long(ui, instructions, "Who you are, the facts it may use, and how to answer", 9);
                small(ui, "Answer up to this many messages");
                *turns = (*turns).max(1);
                number(ui, turns, 1..=30, "");
                ui.add_space(8.0);
                para(ui, tr("Claude sees the last 20 messages of the chat. When they ask for a person, or it can't help, the flow takes the side branch."), 12.0, MUTED());
            }
            Kind::If { cases, .. } => {
                let mut gone = None;
                let n = cases.len();
                for (i, c) in cases.iter_mut().enumerate() {
                    Frame::new().fill(BG()).corner_radius(10).inner_margin(Margin::same(10)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.with_layout(col_layout(), |ui| {
                            hrow(ui, |ui| {
                                label(ui, &format!("{} {}", tr("Way"), i + 1), 13.0, TEXT());
                                farrow(ui, |ui| {
                                    if n > 1 && icon_button(ui, Icon::Close, tr("Remove")).clicked() {
                                        gone = Some(i);
                                    }
                                });
                            });
                            self.test_fields(ui, &mut c.test, (id, i), answers);
                        });
                    });
                    ui.add_space(6.0);
                }
                if let Some(i) = gone {
                    cases.remove(i);
                }
                if cases.len() < 8 && btn(ui, &format!("+ {}", tr("Another way"))).clicked() {
                    cases.push(Case::default());
                }
                ui.add_space(6.0);
                para(ui, tr("The first one that's true is taken. If none is, it goes to Otherwise."), 12.0, MUTED());
            }
            Kind::Hours { from, to, days, .. } => {
                hrow(ui, |ui| {
                    label(ui, tr("From"), 13.5, TEXT());
                    number(ui, from, 0..=23, ":00");
                    label(ui, tr("to"), 13.5, TEXT());
                    number(ui, to, 0..=23, ":00");
                });
                small(ui, "Open on");
                wrap_row(ui, |ui| {
                    for (d, t) in ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"].iter().enumerate() {
                        let d = d as u32;
                        if chip(ui, tr(t), days.contains(&d)).clicked() {
                            if days.contains(&d) { days.retain(|x| *x != d) } else { days.push(d) }
                        }
                    }
                });
            }
            Kind::Wait { minutes, stop_if_reply } => {
                duration(ui, minutes);
                ui.add_space(8.0);
                toggle_row(ui, tr("End the flow if they write in the meantime"), stop_if_reply);
                para(ui, tr("For follow-ups: they only get the next message if they didn't answer."), 12.0, MUTED());
            }
            Kind::List { list, remove } => {
                let names: Vec<String> = self.more.lists.iter().map(|l| l.name.clone()).collect();
                wrap_row(ui, |ui| {
                    for n in &names {
                        if chip(ui, n, list == n).clicked() {
                            *list = n.clone();
                        }
                    }
                });
                ui.add_space(4.0);
                text_field(ui, list, tr("List name"), key("list"));
                toggle_row(ui, tr("Take the chat off this list instead"), remove);
            }
            Kind::Stage { stage } => {
                let stages = self.core.desk.get().stages.clone();
                wrap_row(ui, |ui| {
                    for s in &stages {
                        if chip(ui, tr(s), stage == s).clicked() {
                            *stage = s.clone();
                        }
                    }
                });
            }
            Kind::Note { text } => long(ui, text, "What to write down", 3),
            Kind::Notify { text } => long(ui, text, "What the notification says", 3),
            Kind::HandOver { text } => {
                para(ui, tr("The flow ends, you get a notification, and flows leave this chat alone for two hours."), 12.5, MUTED());
                ui.add_space(6.0);
                long(ui, text, "What the notification says", 3);
            }
            Kind::Set { name, value } => {
                text_field(ui, name, tr("Name, e.g. plan"), key("name"));
                ui.add_space(6.0);
                long(ui, value, "Value", 2);
            }
            Kind::Remind { minutes, text, unless_reply } => {
                small(ui, "After");
                duration(ui, minutes);
                ui.add_space(6.0);
                long(ui, text, "Remind me to…", 2);
                toggle_row(ui, tr("Only if they don't answer by then"), unless_reply);
            }
            Kind::React { emoji } => {
                if let Some(x) = self.emoji_grid(ui, 300.0) {
                    *emoji = x.to_string();
                }
                label(ui, emoji, 26.0, TEXT());
            }
            Kind::Read | Kind::Stop => {
                para(ui, tr("Nothing to set here."), 13.0, MUTED());
            }
            Kind::Http { url, body, save, part } => {
                label(ui, tr("Address"), 12.5, MUTED());
                let r = text_field(ui, url, "https://", key("url"));
                ui.add_space(4.0);
                field_chips(ui, url, r.id, answers);
                small(ui, "Data to send as JSON (empty: only ask)");
                long(ui, body, "{\"name\": \"{name}\"}", 3);
                small(ui, "Keep the answer as");
                text_field(ui, save, tr("e.g. state"), key("save"));
                small(ui, "Only this part of a JSON answer (optional)");
                text_field(ui, part, "order.status", key("part"));
                ui.add_space(6.0);
                para(ui, tr("What you put here goes to that address."), 12.0, MUTED());
            }
            Kind::Jump { to } => {
                for (i, icon, t) in others {
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::click());
                    let on = to == i;
                    if on || resp.hovered() {
                        ui.painter().rect_filled(r, 8, if on { RAISED() } else { HOVER() });
                    }
                    let mx = |x: f32| if he() { r.left() + r.right() - x } else { x };
                    paint_icon(ui.painter(), *icon, Rect::from_center_size(Pos2::new(mx(r.left() + 17.0), r.center().y), Vec2::splat(15.0)), if on { ACCENT() } else { MUTED() });
                    let g = truncated(ui.painter(), t, FontId::proportional(13.0), TEXT(), r.width() - 44.0);
                    ui.painter().galley(Pos2::new(if he() { r.right() - 34.0 - g.size().x } else { r.left() + 34.0 }, r.center().y - g.size().y / 2.0), g, TEXT());
                    if resp.clicked() {
                        *to = *i;
                    }
                }
            }
            Kind::RunFlow { flow } => {
                if flows.is_empty() {
                    para(ui, tr("There's no other flow yet."), 13.0, MUTED());
                }
                for (i, n) in flows {
                    if radio_row(ui, n, flow == i) {
                        *flow = *i;
                    }
                }
            }
        }
    }

    fn test_fields(&mut self, ui: &mut egui::Ui, t: &mut Test, key: (u64, usize), answers: &[String]) {
        let is = |x: &Test, t: &Test| std::mem::discriminant(x) == std::mem::discriminant(t);
        wrap_row(ui, |ui| {
            for (x, n) in [
                (Test::Says { words: Vec::new() }, "They wrote"),
                (Test::Answer { name: answers.first().cloned().unwrap_or_default(), op: "is".into(), value: String::new() }, "An answer"),
                (Test::Saved, "In my contacts"),
                (Test::Stage { stage: String::new() }, "Board"),
                (Test::InList { list: String::new() }, "In a list"),
                (Test::Away, "I'm away from the PC"),
            ] {
                let on = is(&x, t);
                if chip(ui, tr(n), on).clicked() && !on {
                    *t = x;
                }
            }
        });
        ui.add_space(6.0);
        match t {
            Test::Says { words } => word_list(ui, words, uid(("test_words", key))),
            Test::Answer { name, op, value } => {
                wrap_row(ui, |ui| {
                    for a in answers {
                        if chip(ui, &format!("{{{a}}}"), name == a).clicked() {
                            *name = a.clone();
                        }
                    }
                });
                if answers.is_empty() {
                    para(ui, tr("Ask a question first: its answer shows here."), 12.0, MUTED());
                }
                ui.add_space(4.0);
                wrap_row(ui, |ui| {
                    for (o, n) in OPS {
                        if chip(ui, tr(n), op == o).clicked() {
                            *op = o.to_string();
                        }
                    }
                });
                if !matches!(op.as_str(), "empty" | "filled") {
                    ui.add_space(4.0);
                    text_field(ui, value, tr("Value"), uid(("test_value", key)));
                }
            }
            Test::Stage { stage } => {
                let stages = self.core.desk.get().stages.clone();
                wrap_row(ui, |ui| {
                    for s in &stages {
                        if chip(ui, tr(s), stage == s).clicked() {
                            *stage = s.clone();
                        }
                    }
                });
            }
            Test::InList { list } => {
                text_field(ui, list, tr("List name"), uid(("test_list", key)));
            }
            Test::Saved | Test::Away => {}
        }
    }

    // -------------------------------------------------------- the pretend chat

    fn try_pane(&mut self, ui: &mut egui::Ui, e: &mut Editor) {
        let mut sim = e.sim.take().unwrap_or_else(|| Sim::new(&e.flow, tr("Dana Levi")));
        let mut again = false;
        Frame::new().inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
            hrow(ui, |ui| {
                if icon_button(ui, Icon::Close, tr("Close")).clicked() {
                    e.pane = Pane::Start;
                }
                label(ui, tr("Try it"), 16.0, TEXT());
                farrow(ui, |ui| again = btn(ui, tr("Start over")).clicked());
            });
            hrow(ui, |ui| label(ui, tr("You're the customer here. Nothing is sent."), 12.0, MUTED()));
        });
        let h = ui.available_height() - 64.0;
        let w = ui.available_width() - 28.0;
        let mut say: Option<String> = None;
        let mut skip = false;
        let n = sim.log.len();
        let asked = sim.run.state == State::Asked;
        Frame::new().fill(BG()).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
            ui.set_width(w);
            ScrollArea::vertical().id_salt("try_log").max_height(h - 20.0).min_scrolled_height(h - 20.0).auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
                for (i, l) in sim.log.iter().enumerate() {
                    let bw = w - 50.0;
                    match l {
                        // from the customer's side: theirs are the answers you type
                        Line::Theirs(t) => side_bubble(ui, true, bw, t, |ui, w| rich_para(ui, t, 14.0, w)),
                        Line::Mine(t) => side_bubble(ui, false, bw, t, |ui, w| rich_para(ui, t, 14.0, w)),
                        Line::Box(b) => {
                            let mut shown = b.clone();
                            let live = asked && i + 1 == n || asked && sim.log[i + 1..].iter().all(|l| matches!(l, Line::Mine(_) | Line::Theirs(_)));
                            if live {
                                shown.options.clear();
                            }
                            side_bubble(ui, false, bw, "", |ui, w| {
                                rich_para(ui, &shown.text(true), 14.0, w);
                                if live {
                                    ui.add_space(4.0);
                                    for o in b.picks() {
                                        if chip(ui, &o, false).clicked() {
                                            say = Some(o);
                                        }
                                    }
                                }
                            });
                        }
                        Line::Info(icon, t) => {
                            hrow(ui, |ui| {
                                let (r, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                                paint_icon(ui.painter(), *icon, r, MUTED());
                                ui.with_layout(col_layout(), |ui| para(ui, t, 12.0, MUTED()));
                            });
                        }
                    }
                    ui.add_space(5.0);
                }
                if matches!(sim.run.state, State::Until(_)) && !sim.over {
                    skip = btn(ui, tr("Skip the wait")).clicked();
                }
            });
        });
        Frame::new().inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
            let r = text_field(ui, &mut sim.input, tr(if sim.over { "The flow ended. Start over to try again." } else { "Answer as the customer" }), uid("try_in"));
            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !sim.input.trim().is_empty() {
                say = Some(std::mem::take(&mut sim.input));
                r.request_focus();
            }
        });
        if skip {
            if let State::Until(t) = sim.run.state {
                sim.env.now = t;
                sim.go(&e.flow);
            }
        }
        if let Some(t) = say.filter(|_| !sim.over) {
            sim.answer(&e.flow, &t);
        }
        e.sim = if again { None } else { Some(sim) };
    }

    /// Dev shots: `flow:<template>[|start|try|add|<block id>]`.
    pub(super) fn dev_flow(&mut self, i: usize, pane: &str) {
        let mut e = Editor::new(template(i.min(TEMPLATES.len() - 1)));
        e.pane = match pane {
            "try" => Pane::Try,
            "add" => Pane::Add(Spot { under: 0, branch: 0, at: 0 }),
            p => p.parse().map_or(Pane::Start, Pane::Block),
        };
        self.view = View::Automations;
        self.ai.tab = 3;
        self.tools.flow = Some(e);
    }
}

/// A little on/off switch. True when clicked.
fn switch(ui: &mut egui::Ui, r: Rect, id: Id, on: bool) -> bool {
    let resp = ui.interact(r, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let r = Rect::from_center_size(r.center(), Vec2::new(36.0, 20.0));
    ui.painter().rect_filled(r, 10, if on { ACCENT() } else { LINE() });
    let x = if on != he() { r.right() - 10.0 } else { r.left() + 10.0 };
    ui.painter().circle_filled(Pos2::new(x, r.center().y), 7.5, Color32::WHITE);
    resp.tip(tr(if on { "On" } else { "Off" })).clicked()
}

/// A chat bubble, as wide as `text` needs (all of `w` when there's no text to measure).
fn side_bubble(ui: &mut egui::Ui, mine: bool, w: f32, text: &str, add: impl FnOnce(&mut egui::Ui, f32)) {
    let need = text.lines().map(|l| line_galley(ui.painter(), l, FontId::proportional(14.0), TEXT()).size().x).fold(0.0, f32::max);
    let w = if text.is_empty() { w } else { w.min(need + 26.0) };
    let right = mine != he();
    ui.with_layout(Layout::top_down(if right { Align::Max } else { Align::Min }), |ui| {
        Frame::new().fill(if mine { MINE() } else { INCOMING() }).corner_radius(10).inner_margin(Margin::symmetric(10, 7)).show(ui, |ui| {
            ui.set_max_width(w - 20.0);
            ui.with_layout(col_layout(), |ui| add(ui, w - 20.0));
        });
    });
}

fn clear_ids(s: &mut Step) {
    s.id = 0;
    s.kind.branches_mut().into_iter().flatten().for_each(clear_ids);
}

/// The list a spot is in.
fn branch(f: &mut Flow, s: Spot) -> Option<&mut Vec<Step>> {
    if s.under == 0 {
        return Some(&mut f.steps);
    }
    let (list, i) = place(&mut f.steps, s.under)?;
    list[i].kind.branches_mut().into_iter().nth(s.branch)
}

/// Takes a block, with everything under it, to another place. Not into itself.
fn move_step(f: &mut Flow, id: u64, spot: Spot) -> bool {
    let into_itself = find(&f.steps, id).is_none_or(|s| s.id == spot.under || s.kind.branches().into_iter().any(|b| find(b, spot.under).is_some()));
    let Some(before) = branch(f, spot).filter(|_| !into_itself).map(|l| l.iter().position(|s| s.id == id)) else { return false };
    // in its own list, the gaps after it move up by one
    let at = spot.at - usize::from(before.is_some_and(|k| k < spot.at));
    if before == Some(at) {
        return false;
    }
    let Some((list, i)) = place(&mut f.steps, id) else { return false };
    let step = list.remove(i);
    if let Some(l) = branch(f, spot) {
        l.insert(at.min(l.len()), step);
    }
    true
}

fn card_face(ui: &egui::Ui, r: Rect, icon: Icon, name: &str, text: &str, on: bool, over: bool, bad: Option<&str>, start: bool, k: f32) {
    let p = ui.painter();
    let edge = if bad.is_some() { DANGER } else if on { ACCENT() } else { LINE() };
    p.rect(r, 12, if over { HOVER() } else { SURFACE() }, Stroke::new(if on || bad.is_some() { 1.8 } else { 1.0 }, edge), egui::StrokeKind::Inside);
    let mx = |x: f32| if he() { r.left() + r.right() - x } else { x };
    let c = Pos2::new(mx(r.left() + 27.0 * k), r.center().y);
    p.circle_filled(c, 16.0 * k, if start { ACCENT() } else { RAISED() });
    paint_icon(p, icon, Rect::from_center_size(c, Vec2::splat(16.0 * k)), if start { ON_ACCENT() } else { ACCENT() });
    let w = r.width() - 52.0 * k - 30.0;
    let put = |g: Arc<Galley>, y: f32, c: Color32| p.galley(Pos2::new(if he() { r.right() - 52.0 * k - g.size().x } else { r.left() + 52.0 * k }, y), g, c);
    if text.is_empty() {
        let g = truncated(p, name, FontId::proportional(14.0 * k), TEXT(), w);
        let y = r.center().y - g.size().y / 2.0;
        put(g, y, TEXT());
    } else {
        // the arrow sits beside the name; the text has the whole width
        put(truncated(p, name, FontId::proportional(11.5 * k), MUTED(), w), r.top() + 10.0 * k, MUTED());
        put(truncated(p, text, FontId::proportional(13.5 * k), TEXT(), r.width() - 64.0 * k), r.top() + 29.0 * k, TEXT());
    }
}

struct Canvas<'a> {
    /// The zoom.
    k: f32,
    flows: &'a [(u64, String)],
    all: &'a [Step],
    bad: &'a [(u64, &'static str)],
    pane: Pane,
    /// The block the pretend chat is at.
    live: Option<u64>,
    show: Option<u64>,
    acts: &'a mut Vec<Do>,
}

impl Canvas<'_> {
    fn wire(&self, ui: &egui::Ui, a: Pos2, b: Pos2) {
        ui.painter().line_segment([a, b], Stroke::new(1.6, MUTED().gamma_multiply(0.6)));
    }

    /// Blocks under each other from `y`, around `cx`. Returns where the line ends, or None when
    /// nothing comes after.
    fn list(&mut self, ui: &mut egui::Ui, cx: f32, mut y: f32, steps: &[Step], under: u64, branch: usize) -> Option<f32> {
        y = self.gap(ui, cx, y, Spot { under, branch, at: 0 }, steps.is_empty());
        for (i, s) in steps.iter().enumerate() {
            let r = Rect::from_min_size(Pos2::new(cx - W * self.k / 2.0, y), Vec2::new(W, H) * self.k);
            self.block(ui, r, s);
            y = r.bottom();
            if ends(&s.kind) {
                // blocks after it can't be reached; keep them in sight so they can be moved
                if i + 1 == steps.len() {
                    return None;
                }
            } else if !columns(&s.kind).is_empty() {
                match self.fork(ui, cx, y, s) {
                    Some(b) => y = b,
                    None if i + 1 == steps.len() => return None,
                    None => y += fork_height(&s.kind) * self.k,
                }
            }
            y = self.gap(ui, cx, y, Spot { under, branch, at: i + 1 }, i + 1 == steps.len());
        }
        Some(y)
    }

    /// The line to the next block, with a + on it (and a place to drop a block).
    fn gap(&mut self, ui: &mut egui::Ui, cx: f32, y: f32, spot: Spot, last: bool) -> f32 {
        let (k, gap) = (self.k, GAP * self.k);
        let c = Pos2::new(cx, y + gap / 2.0);
        self.wire(ui, Pos2::new(cx, y), Pos2::new(cx, if last { c.y } else { y + gap }));
        let resp = ui.interact(Rect::from_center_size(c, Vec2::splat(30.0 * k)), uid(("flow_plus", spot.under, spot.branch, spot.at)), Sense::click());
        let drop = resp.dnd_hover_payload::<u64>().is_some();
        let on = self.pane == Pane::Add(spot) || drop || resp.hovered();
        let p = ui.painter();
        p.circle(c, if drop { 14.0 } else { 11.0 } * k, if on { ACCENT() } else { SURFACE() }, Stroke::new(1.2, if on { ACCENT() } else { MUTED().gamma_multiply(0.7) }));
        paint_icon(p, Icon::Plus, Rect::from_center_size(c, Vec2::splat(12.0 * k)), if on { ON_ACCENT() } else { MUTED() });
        if let Some(id) = resp.dnd_release_payload::<u64>() {
            self.acts.push(Do::Move(*id, spot));
        }
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).tip(tr("Add a block here")).clicked() {
            self.acts.push(Do::Pane(Pane::Add(spot)));
        }
        y + gap
    }

    fn block(&mut self, ui: &mut egui::Ui, r: Rect, s: &Step) {
        let id = uid(("flow_block", s.id));
        let resp = ui.interact(r, id, Sense::click_and_drag());
        resp.dnd_set_drag_payload(s.id);
        let over = row_hot(ui, id, r);
        let (icon, name, text) = face(&s.kind, self.flows, self.all);
        let why = self.bad.iter().find(|b| b.0 == s.id).map(|b| b.1);
        let on = self.pane == Pane::Block(s.id) || self.live == Some(s.id);
        if self.live == Some(s.id) {
            ui.painter().rect_stroke(r.expand(4.0), 15, Stroke::new(2.0, ACCENT().gamma_multiply(0.45)), egui::StrokeKind::Outside);
        }
        card_face(ui, r, icon, tr(name), &text, on, over, why, false, self.k);
        if self.show == Some(s.id) {
            ui.scroll_to_rect(r.expand(60.0), Some(Align::Center));
        }
        let at = Pos2::new(if he() { r.left() + 16.0 } else { r.right() - 16.0 }, r.top() + 15.0);
        row_menu(ui, &resp, at, |ui| {
            ui.set_min_width(150.0);
            if menu_icon(ui, Icon::Pen, tr("Edit")).clicked() {
                self.acts.push(Do::Pane(Pane::Block(s.id)));
                ui.close();
            }
            if menu_icon(ui, Icon::Copy, tr("Duplicate")).clicked() {
                self.acts.push(Do::Copy(s.id));
                ui.close();
            }
            if menu_icon(ui, Icon::Trash, tr("Delete")).clicked() {
                self.acts.push(Do::Delete(s.id));
                ui.close();
            }
        });
        if resp.dragged() {
            // a small copy follows the mouse
            if let Some(m) = ui.input(|i| i.pointer.hover_pos()) {
                let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, uid("flow_drag")));
                let g = truncated(&p, &if text.is_empty() { tr(name).to_string() } else { text.clone() }, FontId::proportional(13.0), TEXT(), 180.0);
                let b = Rect::from_min_size(m + Vec2::new(12.0, 10.0), g.size() + Vec2::new(20.0, 12.0));
                p.rect(b, 9, SURFACE(), Stroke::new(1.0, ACCENT()), egui::StrokeKind::Inside);
                p.galley(b.min + Vec2::new(10.0, 6.0), g, TEXT());
            }
        }
        let resp = if let Some(w) = why { resp.tip(tr(w)) } else { resp };
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            self.acts.push(Do::Pane(Pane::Block(s.id)));
        }
    }

    /// The branches of a block side by side, and the line that joins them again.
    fn fork(&mut self, ui: &mut egui::Ui, cx: f32, y: f32, s: &Step) -> Option<f32> {
        let cols = columns(&s.kind);
        let plain = matches!(s.kind, Kind::Claude { .. });
        let mut names = branch_names(&s.kind);
        if plain {
            names.insert(0, tr("Finished").into());
        }
        let k = self.k;
        let total = fork_width(&s.kind) * k;
        let bottom = y + fork_height(&s.kind) * k;
        let bus = y + 16.0 * k;
        self.wire(ui, Pos2::new(cx, y), Pos2::new(cx, bus));
        let mut left = 0.0;
        let mut joins = Vec::new();
        let mut tops = Vec::new();
        for (i, col) in cols.iter().enumerate() {
            let w = col.map_or(W * 0.6, |c| width(c)) * k;
            let x = cx - total / 2.0 + left + w / 2.0;
            // the first option is where reading starts
            let x = if he() { 2.0 * cx - x } else { x };
            left += w + SIDE * k;
            tops.push(x);
            let start = y + FORK * k;
            self.wire(ui, Pos2::new(x, bus), Pos2::new(x, start));
            let g = truncated(ui.painter(), &names[i], FontId::proportional(12.5 * k), TEXT(), W * 0.8 * k);
            let pill = Rect::from_center_size(Pos2::new(x, bus + 22.0 * k), g.size() + Vec2::new(20.0, 8.0) * k);
            ui.painter().rect(pill, 12, RAISED(), Stroke::new(1.0, LINE()), egui::StrokeKind::Inside);
            ui.painter().galley(pill.center() - g.size() / 2.0, g, TEXT());
            let end = match col {
                Some(steps) => self.list(ui, x, start, steps, s.id, i - usize::from(plain)),
                None => Some(start),
            };
            if let Some(e) = end {
                // from the last + (or block) down to where they meet
                self.wire(ui, Pos2::new(x, if col.is_some() { e + (11.0 - GAP / 2.0) * k } else { e }), Pos2::new(x, bottom));
                joins.push(x);
            }
        }
        let line = |xs: &[f32]| (xs.iter().copied().fold(cx, f32::min), xs.iter().copied().fold(cx, f32::max));
        let (a, b) = line(&tops);
        self.wire(ui, Pos2::new(a, bus), Pos2::new(b, bus));
        if joins.is_empty() {
            return None;
        }
        let (a, b) = line(&joins);
        self.wire(ui, Pos2::new(a, bottom), Pos2::new(b, bottom));
        Some(bottom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_made_flows_work() {
        let _one = i18n::tests::TURN.lock().unwrap_or_else(|p| p.into_inner());
        for i in 0..TEMPLATES.len() {
            let f = template(i);
            assert!(f.problems().is_empty(), "{}: {:?}", f.name, f.problems());
            assert!(!f.enabled && !f.trusted, "{} must not start by itself", f.name);
            // the pretend chat reaches an end with someone who answers sensibly
            let mut s = Sim::new(&f, "Dana Levi");
            for _ in 0..30 {
                if s.over {
                    break;
                }
                match s.run.state {
                    State::Until(t) => {
                        s.env.now = t;
                        s.go(&f);
                    }
                    _ => {
                        let a = match s.run.at.and_then(|id| find(&f.steps, id)).map(|s| &s.kind) {
                            Some(Kind::Ask { check: Check::Email, .. }) => "dana@example.com",
                            Some(Kind::Ask { check: Check::Date, .. }) => "24/12",
                            _ => "1",
                        };
                        s.answer(&f, a);
                    }
                }
            }
            assert!(s.over, "{} never ends", f.name);
        }
    }

    #[test]
    fn ready_made_flows_only_use_fields_they_have() {
        let _one = i18n::tests::TURN.lock().unwrap_or_else(|p| p.into_inner());
        for lang in ["en", "he"] {
            i18n::set_lang(lang);
            for i in 0..TEMPLATES.len() {
                let f = template(i);
                let known: Vec<String> = crate::desk::FIELDS.iter().map(|x| x.0.trim_matches(['{', '}']).to_string()).chain(f.answers()).chain(["message".into()]).collect();
                let all = serde_json::to_string(&f.steps).unwrap();
                // JSON's own braces are followed by a quote
                for part in all.split('{').skip(1).filter(|p| !p.starts_with('"')) {
                    let field = part.split('}').next().unwrap_or("");
                    assert!(known.iter().any(|k| k == field), "{lang}, {}: {{{field}}} isn't one of {known:?}", f.name);
                }
                assert!(f.problems().is_empty());
            }
        }
        i18n::set_lang("en");
    }

    #[test]
    fn a_block_moves_to_any_gap_but_its_own() {
        let msg = |id| Step { id, kind: Kind::Message { text: format!("{id}") } };
        let mut f = Flow { steps: vec![msg(1), msg(2), msg(3), Step { id: 4, kind: Kind::If { cases: vec![Case::default()], other: vec![msg(5)] } }], ..Default::default() };
        let ids = |l: &[Step]| l.iter().map(|s| s.id).collect::<Vec<_>>();
        let top = |at| Spot { under: 0, branch: 0, at };
        assert!(move_step(&mut f, 1, top(3)));
        assert_eq!(ids(&f.steps), [2, 3, 1, 4]);
        assert!(move_step(&mut f, 1, top(0)));
        assert_eq!(ids(&f.steps), [1, 2, 3, 4]);
        // the gaps right before and after it are where it already is
        assert!(!move_step(&mut f, 2, top(1)) && !move_step(&mut f, 2, top(2)));
        // into a branch, and out again
        assert!(move_step(&mut f, 2, Spot { under: 4, branch: 1, at: 1 }));
        assert_eq!((ids(&f.steps), ids(f.steps[2].kind.branches()[1])), (vec![1, 3, 4], vec![5, 2]));
        assert!(move_step(&mut f, 5, top(3)));
        assert_eq!((ids(&f.steps), ids(f.steps[2].kind.branches()[1])), (vec![1, 3, 4, 5], vec![2]));
        // never into itself, nor to a place that isn't there
        assert!(!move_step(&mut f, 4, Spot { under: 4, branch: 0, at: 0 }) && !move_step(&mut f, 1, Spot { under: 99, branch: 0, at: 0 }));
        assert_eq!(f.count(), 5);
    }

    #[test]
    fn a_menu_is_as_wide_as_its_branches() {
        let f = template(0);
        assert!(width(&f.steps) >= 4.0 * W);
        assert!(height(&f.steps) > 4.0 * H);
        assert_eq!(width(&[]), W);
    }
}
