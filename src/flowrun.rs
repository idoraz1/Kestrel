//! Runs flows on real chats: starts them, sends what they say, waits for answers and votes.
//!
//! Safety: only fresh messages start or continue a flow (never history that syncs in), never
//! status, channels or broadcasts. It stops when you answer the chat yourself, when they write
//! "stop", after 24 hours without an answer and after `MAX_STEPS` blocks. Messages follow the
//! agent mode (send, wait for approval, or nothing) unless you allowed that flow to send by
//! itself, and always count against the per-minute limit.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::ai::FlowReply;
use crate::core::{Actor, AgentMode, AppEvent, ConnState, Core, SendOutcome};
use crate::desk::{BoxMsg, BoxStyle, Reminder};
use crate::flows::{Act, Env, Flow, Got, Kind, ONCE, Run, State, Test, Tick, Trigger, json_part, says, walk};
use crate::store::Message;

/// Only messages this fresh count: history synced after a reconnect never does.
const FRESH_SECS: i64 = 600;
/// A question nobody answered is given up after this.
const GIVE_UP_SECS: i64 = 24 * 3600;
/// Flows leave a chat alone for this long after you answered it, or took it over.
const PAUSE_SECS: i64 = 2 * 3600;
const STOP_WORDS: [&str; 7] = ["stop", "unsubscribe", "stop all", "עצור", "הפסק", "תפסיק", "הסר"];

/// The flows you built (flows.json).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Flows {
    pub flows: Vec<Flow>,
}

/// What's running, and what ran (flow_runs.json).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Runs {
    /// One per chat.
    pub runs: BTreeMap<String, Run>,
    /// "flow|chat" → when it last started there.
    pub last: BTreeMap<String, i64>,
    /// Chats flows keep out of until this time (`i64::MAX`: they asked to stop).
    pub paused: BTreeMap<String, i64>,
    /// Flow → (times started, times it reached the end).
    pub count: BTreeMap<u64, (u32, u32)>,
}

impl Flows {
    pub fn get(&self, id: u64) -> Option<&Flow> {
        self.flows.iter().find(|f| f.id == id)
    }

    pub fn put(&mut self, mut f: Flow) -> u64 {
        f.fix_ids();
        if f.id == 0 {
            f.id = crate::automation::next_id();
        }
        let id = f.id;
        match self.flows.iter_mut().find(|x| x.id == id) {
            Some(x) => *x = f,
            None => self.flows.push(f),
        }
        id
    }
}

/// One thing at a time per chat: an answer waits until the flow has finished talking.
fn chat_lock(chat: &str) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: LazyLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> = LazyLock::new(Default::default);
    LOCKS.lock().unwrap_or_else(|p| p.into_inner()).entry(chat.to_string()).or_default().clone()
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn is_person(chat: &str) -> bool {
    chat.ends_with("@s.whatsapp.net") || chat.ends_with("@lid")
}

pub fn paused(core: &Core, chat: &str) -> bool {
    core.runs.get().paused.get(chat).is_some_and(|t| *t > now())
}

/// They wrote "stop": nothing automatic goes there until you allow it again.
pub fn opted_out(core: &Core, chat: &str) -> bool {
    core.runs.get().paused.get(chat) == Some(&i64::MAX)
}

fn running(core: &Core, chat: &str) -> Option<(Run, Flow)> {
    let run = core.runs.get().runs.get(chat).cloned()?;
    let flow = core.flows.get().get(run.flow).cloned()?;
    Some((run, flow))
}

fn save(core: &Core, run: &Run) {
    core.runs.change(|r| r.runs.insert(run.chat.clone(), run.clone()));
}

/// Take a run off a chat (if it's still that one).
fn end(core: &Core, run: &Run, finished: bool) {
    core.runs.change(|r| {
        if r.runs.get(&run.chat).is_some_and(|x| x.id == run.id) {
            r.runs.remove(&run.chat);
            if finished {
                r.count.entry(run.flow).or_default().1 += 1;
            }
        }
    });
    core.emit(AppEvent::ChatsChanged);
}

/// You (or an agent) stop the flow in a chat.
pub fn stop(core: &Core, chat: &str) -> bool {
    #[cfg(feature = "desktop")]
    crate::link::stop_there(core, chat, false);
    let had = core.runs.change(|r| r.runs.remove(chat).is_some());
    core.emit(AppEvent::ChatsChanged);
    had
}

/// They asked to stop once; you say it's fine again.
pub fn allow_again(core: &Core, chat: &str) {
    #[cfg(feature = "desktop")]
    crate::link::stop_there(core, chat, true);
    core.runs.change(|r| r.paused.remove(chat));
    core.emit(AppEvent::ChatsChanged);
}

/// Say something to you: a note from a flow, or what went wrong in one.
fn tell(core: &Core, chat: &str, text: String) {
    let name = core.display_name(chat);
    crate::web::keep_notice(core, chat, &name, &text);
    core.emit(AppEvent::Reminder { chat: chat.to_string(), name, text });
}

fn actor(f: &Flow, run: &Run) -> Actor {
    if run.trusted { Actor::Flow(f.name.clone()) } else { Actor::Agent(format!("flow: {}", f.name)) }
}

async fn env(core: &Core, f: &Flow, chat: &str) -> Env {
    let mut lists = false;
    walk(&f.steps, &mut |s| lists |= matches!(&s.kind, Kind::If { cases, .. } if cases.iter().any(|c| matches!(c.test, Test::InList { .. }))));
    let lists = if lists { core.wa.lists(core).await.unwrap_or_default().into_iter().filter(|l| l.chats.iter().any(|c| c == chat)).map(|l| l.name).collect() } else { Vec::new() };
    Env {
        name: core.display_name(chat),
        phone: crate::desk::phone_of(chat),
        hebrew: core.cfg().language == "he",
        saved: core.store.is_saved_contact(chat),
        away: crate::away::away(),
        stage: core.desk.get().card(chat).stage,
        lists,
        ..Env::at_now()
    }
}

/// The flow this message starts, if any.
fn starts(core: &Core, m: &Message) -> Option<Flow> {
    let chat = m.chat_jid.as_str();
    let all = core.flows.get();
    let runs = core.runs.get();
    all.flows
        .iter()
        .filter(|f| f.enabled && f.problems().is_empty())
        .find(|f| {
            fits(f, chat)
                && rested(f, &runs, chat)
                && match &f.trigger {
                    Trigger::Any => true,
                    Trigger::Keywords { words } => says(&m.text, words),
                    Trigger::First { days } => {
                        let before = core.store.messages(chat, 12, None).unwrap_or_default().into_iter().filter(|x| x.id != m.id && x.kind != "system" && x.ts <= m.ts).map(|x| x.ts).max();
                        match before {
                            None => true,
                            Some(t) => *days > 0 && m.ts - t >= i64::from(*days) * 86400,
                        }
                    }
                    Trigger::MissedCall | Trigger::Manual => false,
                }
        })
        .cloned()
}

fn fits(f: &Flow, chat: &str) -> bool {
    match f.scope.as_str() {
        "all" => true,
        "chats" => f.chats.iter().any(|c| c == chat),
        _ => is_person(chat),
    }
}

/// Enough time passed since it last ran in this chat.
fn rested(f: &Flow, runs: &Runs, chat: &str) -> bool {
    match runs.last.get(&format!("{}|{chat}", f.id)) {
        None => true,
        Some(_) if f.again_hours == ONCE => false,
        Some(t) => now() - t >= i64::from(f.again_hours) * 3600,
    }
}

fn begin(core: &Core, f: &Flow, chat: &str) -> Run {
    let run = Run::new(f, chat, now());
    core.runs.change(|r| {
        r.last.insert(format!("{}|{chat}", f.id), now());
        r.count.entry(f.id).or_default().0 += 1;
        r.runs.insert(chat.to_string(), run.clone());
    });
    run
}

/// A message arrived. True when a flow takes care of it (so auto-reply rules leave it alone).
pub async fn message(core: &Arc<Core>, m: &Message) -> bool {
    let chat = m.chat_jid.as_str();
    if m.from_me || !(is_person(chat) || chat.ends_with("@g.us")) || matches!(m.kind.as_str(), "system" | "reaction" | "protocol") {
        return false;
    }
    if now() - m.ts > FRESH_SECS || !matches!(core.conn_state(), ConnState::Connected { .. }) {
        return false;
    }
    let lock = chat_lock(chat);
    let _one = lock.lock().await;
    let mut ended = None;
    if let Some((mut run, f)) = running(core, chat) {
        // in a group it talks with the person who started it
        if !run.who.is_empty() && run.who != m.sender {
            return false;
        }
        if is_stop(&m.text) {
            core.runs.change(|r| r.paused.insert(chat.to_string(), i64::MAX));
            end(core, &run, false);
            core.audit(&actor(&f, &run), "flow stopped", &format!("{} asked it to stop", core.display_name(chat)));
            return true;
        }
        run.heard_id = m.id.clone();
        if run.state == State::Asked {
            // written before the question went out: not an answer to it
            if m.ts < run.moved {
                return true;
            }
            heard(core, &f, run, &m.text).await;
            return true;
        }
        if run.ends_on_reply(&f) {
            end(core, &run, true);
            ended = Some(f.id);
        } else {
            run.heard = m.text.clone();
            save(core, &run);
            return true;
        }
    }
    if paused(core, chat) {
        return false;
    }
    let Some(f) = starts(core, m).filter(|f| Some(f.id) != ended) else { return ended.is_some() };
    if core.cfg().agent_mode == AgentMode::ReadOnly && !f.trusted {
        return false;
    }
    let mut run = begin(core, &f, chat);
    run.heard = m.text.clone();
    run.heard_id = m.id.clone();
    if chat.ends_with("@g.us") {
        run.who = m.sender.clone();
    }
    drive(core, f, run).await;
    true
}

fn is_stop(text: &str) -> bool {
    let t = text.trim().trim_end_matches(['.', '!']).to_lowercase();
    STOP_WORDS.contains(&t.as_str())
}

/// Someone voted in a poll: if a flow asked it, that's their answer.
pub async fn vote(core: &Arc<Core>, chat: &str, poll: &str, voter: &str, options: &[String]) {
    let Some(pick) = options.first() else { return };
    let lock = chat_lock(chat);
    let _one = lock.lock().await;
    let Some((run, f)) = running(core, chat) else { return };
    if run.state != State::Asked || run.poll != poll || (!run.who.is_empty() && run.who != voter) {
        return;
    }
    heard(core, &f, run, pick).await;
}

pub async fn missed_call(core: &Arc<Core>, chat: &str) {
    if !is_person(chat) || paused(core, chat) {
        return;
    }
    let lock = chat_lock(chat);
    let _one = lock.lock().await;
    let f = {
        let (all, runs) = (core.flows.get(), core.runs.get());
        if runs.runs.contains_key(chat) {
            return;
        }
        all.flows.iter().find(|f| f.enabled && f.trigger == Trigger::MissedCall && f.problems().is_empty() && fits(f, chat) && rested(f, &runs, chat)).cloned()
    };
    let Some(f) = f.filter(|f| f.trusted || core.cfg().agent_mode != AgentMode::ReadOnly) else { return };
    let run = begin(core, &f, chat);
    drive(core, f, run).await;
}

/// Start a flow in a chat by hand. `by_me`: from the app itself, so it sends right away.
/// `vars`: answers it already has.
pub fn start(core: &Arc<Core>, id: u64, chat: &str, by_me: bool, vars: BTreeMap<String, String>) -> Result<()> {
    let f = core.flows.get().get(id).cloned().ok_or_else(|| anyhow!("no such flow"))?;
    if let Some((_, p)) = f.problems().first() {
        bail!("this flow isn't finished: {p}");
    }
    if !(is_person(chat) || chat.ends_with("@g.us")) {
        bail!("flows run in chats and groups only");
    }
    if !by_me {
        if core.cfg().agent_mode == AgentMode::ReadOnly {
            bail!("agent mode is read-only: the user has not allowed agents to act");
        }
        if opted_out(core, chat) {
            bail!("this person asked automatic messages to stop");
        }
    }
    // flows run on your server: it starts there
    #[cfg(feature = "desktop")]
    if !core.runs_here() {
        crate::link::start_there(core, id, chat, by_me, vars);
        return Ok(());
    }
    let (core, chat) = (core.clone(), chat.to_string());
    core.rt.clone().spawn(async move {
        let lock = chat_lock(&chat);
        let _one = lock.lock().await;
        core.runs.change(|r| r.paused.remove(&chat));
        let mut run = begin(&core, &f, &chat);
        run.trusted = by_me;
        run.by_me = by_me;
        run.vars = vars;
        if let Ok(Some(m)) = core.store.messages(&chat, 20, None).map(|v| v.into_iter().rev().find(|m| !m.from_me && m.kind != "system")) {
            run.heard = m.text;
            run.heard_id = m.id;
        }
        drive(&core, f, run).await;
    });
    Ok(())
}

/// Every few seconds: waits that are over, and questions nobody answered.
pub fn tick(core: &Arc<Core>) {
    if !matches!(core.conn_state(), ConnState::Connected { .. }) {
        return;
    }
    let t = now();
    let list: Vec<Run> = core.runs.get().runs.values().cloned().collect();
    for run in list {
        let ready = match run.state {
            State::Until(at) => at <= t,
            State::Asked if t - run.moved > GIVE_UP_SECS => {
                end(core, &run, false);
                false
            }
            // Kestrel was closed in the middle of it
            State::Go => t - run.moved > 90,
            State::Asked => false,
        };
        if !ready {
            continue;
        }
        let core = core.clone();
        core.rt.clone().spawn(async move {
            let lock = chat_lock(&run.chat);
            let Ok(_one) = lock.try_lock() else { return };
            // it may have moved on while we waited
            match running(&core, &run.chat) {
                Some((now_, f)) if now_ == run => drive(&core, f, now_).await,
                _ => {}
            }
        });
    }
}

/// One of your own messages. If a flow didn't write it, you did: the flow steps aside.
pub async fn own_message(core: &Arc<Core>, m: &Message) {
    if core.runs.get().runs.get(&m.chat_jid).is_none() || now() - m.ts > FRESH_SECS || matches!(m.kind.as_str(), "system" | "reaction" | "protocol") {
        return;
    }
    // what a flow sends arrives here before its id is known
    tokio::time::sleep(Duration::from_secs(3)).await;
    let Some((run, f)) = running(core, &m.chat_jid) else { return };
    if !f.stop_on_me || m.ts < run.started || run.sent.iter().any(|s| *s == m.id || *s == m.text) {
        return;
    }
    core.runs.change(|r| {
        r.paused.insert(m.chat_jid.clone(), now() + PAUSE_SECS);
        r.runs.remove(&m.chat_jid);
    });
    core.audit(&actor(&f, &run), "flow stopped", &format!("you answered {}", core.display_name(&m.chat_jid)));
    core.emit(AppEvent::ChatsChanged);
}

/// Their answer to what the flow asked.
async fn heard(core: &Arc<Core>, f: &Flow, mut run: Run, text: &str) {
    let e = env(core, f, &run.chat).await;
    match run.hear(f, text, &e) {
        Some(Act::Say(t)) => {
            // "please choose one of the options": then it keeps waiting
            if let Err(err) = say(core, f, &mut run, &t).await {
                return failed(core, f, &run, &err);
            }
            run.moved = now();
            save(core, &run);
            return;
        }
        Some(Act::Save(k, v)) => core.desk.change(|d| d.edit_card(&run.chat, |c| drop(c.facts.insert(k, v)))),
        _ => {}
    }
    drive(core, f.clone(), run).await;
}

fn failed(core: &Core, f: &Flow, run: &Run, e: &anyhow::Error) {
    core.audit(&actor(f, run), "flow failed", &format!("{}: {e}", core.display_name(&run.chat)));
    end(core, run, false);
    tell(core, &run.chat, format!("⚠ {}: {e}", f.name));
}

/// Go on until it has to wait or it's over. The caller holds the chat's lock.
async fn drive(core: &Arc<Core>, mut f: Flow, mut run: Run) {
    loop {
        let e = env(core, &f, &run.chat).await;
        let t = run.tick(&f, &e);
        // you stopped it, or answered yourself, while it was talking
        if core.runs.get().runs.get(&run.chat).is_none_or(|x| x.id != run.id) {
            return;
        }
        match t {
            Tick::Reply | Tick::Until(_) => return save(core, &run),
            Tick::Done => return end(core, &run, true),
            Tick::Do(Act::Flow(id)) => {
                let Some(next) = core.flows.get().get(id).filter(|n| n.problems().is_empty()).cloned() else {
                    return failed(core, &f, &run, &anyhow!("the flow it goes to is missing or not finished"));
                };
                core.runs.change(|r| r.count.entry(next.id).or_default().0 += 1);
                run.trusted = run.trusted && (next.trusted || run.by_me);
                run.flow = next.id;
                run.at = next.steps.first().map(|s| s.id);
                run.tries = 0;
                run.state = State::Go;
                f = next;
            }
            Tick::Do(act) => match perform(core, &f, &mut run, act).await {
                Ok(got) => run.done(&f, got),
                Err(err) => return failed(core, &f, &run, &err),
            },
        }
        run.moved = now();
        if core.runs.get().runs.get(&run.chat).is_none_or(|x| x.id != run.id) {
            return;
        }
        save(core, &run);
    }
}

/// Wait for room under the per-minute limit.
async fn room(core: &Core, run: &Run) -> Result<()> {
    for _ in 0..24 {
        if core.agent_sends_last_minute() < core.cfg().agent_sends_per_minute.max(1) as usize {
            // agent sends take their slot themselves
            return if run.trusted { core.take_agent_send_slot() } else { Ok(()) };
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
    bail!("too many messages in a short time")
}

/// Show "typing…" for about as long as a quick typist would need.
async fn type_for(core: &Core, run: &Run, text: &str) {
    if !run.trusted && core.cfg().agent_mode != AgentMode::FullControl {
        return;
    }
    let _ = core.wa.typing(&run.chat, true).await;
    tokio::time::sleep(Duration::from_millis((600 + 18 * text.chars().count() as u64).min(3500))).await;
}

async fn say(core: &Arc<Core>, f: &Flow, run: &mut Run, text: &str) -> Result<()> {
    if text.trim().is_empty() {
        return Ok(());
    }
    room(core, run).await?;
    type_for(core, run, text).await;
    let out = core.send_text(actor(f, run), &run.chat, text).await?;
    sent(run, out, text);
    Ok(())
}

fn sent(run: &mut Run, out: SendOutcome, text: &str) {
    match out {
        SendOutcome::Sent { id, .. } => run.sent.push(id),
        // it goes out later, when you approve it: known by its words
        SendOutcome::PendingApproval { .. } => run.sent.push(text.to_string()),
    }
    let n = run.sent.len();
    run.sent.drain(..n.saturating_sub(20));
}

async fn perform(core: &Arc<Core>, f: &Flow, run: &mut Run, act: Act) -> Result<Got> {
    let chat = run.chat.clone();
    match act {
        Act::Say(t) => say(core, f, run, &t).await?,
        Act::Choose(b) => {
            let b = usable(core, run, b);
            if b.problem().is_some() {
                return Ok(Got::Nothing);
            }
            room(core, run).await?;
            type_for(core, run, &b.text(true)).await;
            // the text before a poll is a message of its own
            run.sent.push(b.text(false));
            let out = core.send_box(actor(f, run), &chat, &b).await?;
            if let SendOutcome::Sent { id, .. } = &out {
                run.poll = id.clone();
            }
            sent(run, out, &b.text(true));
        }
        Act::File { path, caption } => {
            room(core, run).await?;
            let id = core.send_file(actor(f, run), &chat, &crate::sync::file(&path), &caption).await?;
            run.sent.push(id);
        }
        Act::Claude(how) => {
            let history = core.store.messages(&chat, 20, None).unwrap_or_default();
            let name = core.display_name(&chat);
            match crate::ai::flow_reply(core, &how, &name, history).await? {
                FlowReply::Say(t) => say(core, f, run, &t).await?,
                FlowReply::Nothing => {}
                FlowReply::Person => return Ok(Got::Person),
            }
        }
        Act::List { list, on } => {
            let all = core.wa.lists(core).await?;
            match all.iter().find(|l| l.id == list || l.name.eq_ignore_ascii_case(list.trim())) {
                Some(l) => core.wa.set_in_list(core, &l.id, &chat, on).await?,
                None if on => drop(core.wa.create_list(core, &list, &[chat]).await?),
                None => {}
            }
        }
        Act::Stage(s) => core.desk.change(|d| d.set_stage(&chat, &s)),
        Act::Note(t) => core.desk.change(|d| {
            d.edit_card(&chat, |c| {
                let line = format!("{}  {t}", crate::clock::now().format("%d/%m %H:%M"));
                c.note = if c.note.trim().is_empty() { line } else { format!("{}\n{line}", c.note.trim_end()) };
            })
        }),
        Act::Save(k, v) => {
            if !k.is_empty() {
                core.desk.change(|d| d.edit_card(&chat, |c| drop(c.facts.insert(k, v.clone()))));
            }
            return Ok(Got::Text(v));
        }
        Act::Remind { minutes, text, unless_reply } => {
            let r = Reminder { id: crate::automation::next_id(), chat_name: core.display_name(&chat), chat, text, at: now() + i64::from(minutes) * 60, made: now(), unless_reply, due: false };
            core.desk.change(|d| d.reminders.push(r));
        }
        Act::Notify(t) => tell(core, &chat, if t.is_empty() { f.name.clone() } else { t }),
        Act::React(e) => {
            if !run.heard_id.is_empty() {
                core.react(actor(f, run), &chat, &run.heard_id, &e).await?;
            }
        }
        Act::Read => drop(core.mark_read(actor(f, run), &chat).await?),
        Act::Http { url, body, part } => return Ok(Got::Text(json_part(&ask_web(url, body).await?, &part))),
        Act::HandOver(t) => {
            core.runs.change(|r| r.paused.insert(chat.clone(), now() + PAUSE_SECS));
            core.audit(&actor(f, run), "handed over", &core.display_name(&chat));
            tell(core, &chat, if t.is_empty() { "✋".into() } else { format!("✋ {t}") });
        }
        Act::Flow(_) => {}
    }
    Ok(Got::Nothing)
}

/// A box in the style that can go out: only text can wait for your approval, and buttons only
/// go when you allowed them.
fn usable(core: &Core, run: &Run, mut b: BoxMsg) -> BoxMsg {
    let cfg = core.cfg();
    if !run.trusted && cfg.agent_mode == AgentMode::Approve {
        b.style = BoxStyle::Numbers;
    } else if b.style == BoxStyle::Buttons && !cfg.biz_buttons {
        b.style = BoxStyle::Poll;
    }
    b
}

/// GET, or POST with a JSON body. The answer's text, at most 256 KB, within 15 seconds.
async fn ask_web(url: String, body: String) -> Result<String> {
    tokio::task::spawn_blocking(move || {
        let agent = crate::net::agent(15);
        let mut res = if body.trim().is_empty() { agent.get(&url).call() } else { agent.post(&url).header("content-type", "application/json").send(&body) }.map_err(|e| anyhow!("the web request failed: {e}"))?;
        res.body_mut().with_config().limit(256 * 1024).read_to_string().map_err(|e| anyhow!("the web request failed: {e}"))
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_bare_stop_stops() {
        assert!(is_stop(" STOP! "));
        assert!(is_stop("הפסק"));
        assert!(!is_stop("don't stop sending me these"));
    }

    #[test]
    fn a_flow_rests_between_runs() {
        let mut runs = Runs::default();
        let mut f = Flow { id: 5, again_hours: 12, ..Default::default() };
        assert!(rested(&f, &runs, "a"));
        runs.last.insert("5|a".into(), now() - 3600);
        assert!(!rested(&f, &runs, "a"));
        assert!(rested(&f, &runs, "b"));
        f.again_hours = 1;
        assert!(rested(&f, &runs, "a"));
        f.again_hours = ONCE;
        assert!(!rested(&f, &runs, "a"));
        assert!(fits(&f, "1@s.whatsapp.net") && !fits(&f, "1@g.us"));
    }
}
