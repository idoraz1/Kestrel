//! Messages with something to choose from. Sending your own boxes (as a poll, as numbers, or as
//! WhatsApp Business buttons when that's allowed), and reading and answering the ones
//! businesses send: buttons, lists and templates.

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use whatsapp_rust::prelude::*;

use crate::core::{Actor, Core, SendOutcome, clip};
use crate::desk::{BoxMsg, BoxStyle};
use crate::store::Message;
use crate::wa::WaHandle;
use wa::message::interactive_message::InteractiveMessage as Kind;
use wa::message::template_message::Format as Template;

/// What a button on a business message does.
#[derive(Debug, Clone, PartialEq)]
pub enum Tap {
    /// Answers with this button. `how`: which kind of answer its message expects.
    Reply { id: String, how: Answer, index: u32 },
    Url(String),
    Call(String),
    Copy(String),
    /// Opens a list: (section title, rows of (title, small text, id)).
    List { how: Answer, sections: Vec<(String, Vec<(String, String, String)>)> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Buttons,
    Template,
    List,
    Flow,
}

/// A business message with buttons or a list.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Choices {
    pub title: String,
    pub body: String,
    pub footer: String,
    pub taps: Vec<(String, Tap)>,
}

fn s(v: &Option<String>) -> String {
    v.clone().unwrap_or_default()
}

/// One native-flow button. Unknown kinds (payments, forms) only work on the phone: no button.
fn flow_button(name: &str, params: &str, index: u32) -> Option<(String, Tap)> {
    let v: Value = serde_json::from_str(params).unwrap_or(Value::Null);
    let get = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let label = if get("display_text").is_empty() { get("title") } else { get("display_text") };
    let tap = match name {
        "quick_reply" => Tap::Reply { id: get("id"), how: Answer::Template, index },
        "cta_url" => Tap::Url(if get("url").is_empty() { get("merchant_url") } else { get("url") }),
        "cta_call" => Tap::Call(get("phone_number")),
        "cta_copy" => Tap::Copy(get("copy_code")),
        "single_select" => {
            let list = |v: &Value, k: &str| v.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
            let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            let sections = list(&v, "sections")
                .iter()
                .map(|sec| (text(sec, "title"), list(sec, "rows").iter().map(|r| (text(r, "title"), text(r, "description"), text(r, "id"))).collect()))
                .collect();
            Tap::List { how: Answer::Flow, sections }
        }
        _ => return None,
    };
    (!label.is_empty()).then_some((label, tap))
}

fn interactive(m: &wa::message::InteractiveMessage) -> Option<Choices> {
    let mut c = Choices {
        title: m.header.as_option().map(|h| s(&h.title)).unwrap_or_default(),
        body: m.body.as_option().map(|b| s(&b.text)).unwrap_or_default(),
        footer: m.footer.as_option().map(|f| s(&f.text)).unwrap_or_default(),
        taps: Vec::new(),
    };
    match &m.interactive_message {
        Some(Kind::NativeFlowMessage(f)) => {
            c.taps = f.buttons.iter().enumerate().filter_map(|(i, b)| flow_button(b.name.as_deref()?, b.button_params_json.as_deref().unwrap_or(""), i as u32)).collect();
        }
        // cards side by side: their texts, one under the other
        Some(Kind::CarouselMessage(cards)) => {
            for x in cards.cards.iter().filter_map(interactive) {
                let part = [x.title, x.body].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n");
                c.body = [c.body, part].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n\n");
                c.taps.extend(x.taps.into_iter().filter(|(_, t)| !matches!(t, Tap::Reply { .. } | Tap::List { .. })));
            }
        }
        _ => {}
    }
    (!c.body.is_empty() || !c.title.is_empty() || !c.taps.is_empty()).then_some(c)
}

fn hydrated(t: &wa::message::template_message::HydratedFourRowTemplate) -> Choices {
    use wa::hydrated_template_button::HydratedButton as B;
    use wa::message::template_message::hydrated_four_row_template::Title;
    let taps = t.hydrated_buttons.iter().enumerate().filter_map(|(i, b)| {
        let index = b.index.unwrap_or(i as u32);
        Some(match b.hydrated_button.as_ref()? {
            B::QuickReplyButton(q) => (s(&q.display_text), Tap::Reply { id: s(&q.id), how: Answer::Template, index }),
            B::UrlButton(u) => (s(&u.display_text), Tap::Url(s(&u.url))),
            B::CallButton(c) => (s(&c.display_text), Tap::Call(s(&c.phone_number))),
            _ => return None,
        })
    });
    Choices {
        title: if let Some(Title::HydratedTitleText(x)) = &t.title { x.clone() } else { String::new() },
        body: s(&t.hydrated_content_text),
        footer: s(&t.hydrated_footer_text),
        taps: taps.collect(),
    }
}

/// The choices in a message, if it's one of the business kinds.
pub fn choices(msg: &wa::Message) -> Option<Choices> {
    let b = msg.get_base_message();
    if let Some(m) = b.interactive_message.as_option() {
        return interactive(m);
    }
    if let Some(m) = b.buttons_message.as_option() {
        use wa::message::buttons_message::Header;
        return Some(Choices {
            title: if let Some(Header::Text(t)) = &m.header { t.clone() } else { String::new() },
            body: s(&m.content_text),
            footer: s(&m.footer_text),
            taps: m
                .buttons
                .iter()
                .enumerate()
                .filter_map(|(i, x)| {
                    if let Some(f) = x.native_flow_info.as_option() {
                        return flow_button(f.name.as_deref()?, f.params_json.as_deref().unwrap_or(""), i as u32);
                    }
                    let t = x.button_text.as_option().map(|t| s(&t.display_text)).unwrap_or_default();
                    (!t.is_empty()).then(|| (t, Tap::Reply { id: s(&x.button_id), how: Answer::Buttons, index: i as u32 }))
                })
                .collect(),
        });
    }
    if let Some(m) = b.list_message.as_option() {
        let sections: Vec<_> = m.sections.iter().map(|x| (s(&x.title), x.rows.iter().map(|r| (s(&r.title), s(&r.description), s(&r.row_id))).collect::<Vec<_>>())).collect();
        let open = s(&m.button_text);
        let open = if open.is_empty() { "Options".to_string() } else { open };
        return Some(Choices {
            title: s(&m.title),
            body: s(&m.description),
            footer: s(&m.footer_text),
            taps: if sections.iter().all(|x| x.1.is_empty()) { Vec::new() } else { vec![(open, Tap::List { how: Answer::List, sections })] },
        });
    }
    let t = b.template_message.as_option()?;
    if let Some(h) = t.hydrated_template.as_option() {
        return Some(hydrated(h));
    }
    match &t.format {
        Some(Template::HydratedFourRowTemplate(h)) => Some(hydrated(h)),
        Some(Template::InteractiveMessageTemplate(i)) => interactive(i),
        _ => None,
    }
}

/// Text for the chat list, notifications and agents: ("buttons", …) for a message with choices,
/// ("text", …) for the answer someone tapped.
pub fn summary(msg: &wa::Message) -> Option<(&'static str, String)> {
    if let Some(t) = answer_text(msg) {
        return Some(("text", t));
    }
    let c = choices(msg)?;
    let text = [c.title, c.body].into_iter().filter(|t| !t.trim().is_empty()).collect::<Vec<_>>().join("\n");
    let text = if text.is_empty() { c.taps.iter().map(|t| t.0.as_str()).collect::<Vec<_>>().join(" / ") } else { text };
    (!text.is_empty()).then_some(("buttons", text))
}

/// What someone picked, when a message is the answer to buttons or a list.
fn answer_text(msg: &wa::Message) -> Option<String> {
    let b = msg.get_base_message();
    if let Some(r) = b.template_button_reply_message.as_option() {
        return r.selected_display_text.clone().or_else(|| r.selected_id.clone());
    }
    if let Some(r) = b.buttons_response_message.as_option() {
        use wa::message::buttons_response_message::Response;
        return match &r.response {
            Some(Response::SelectedDisplayText(t)) => Some(t.clone()),
            _ => r.selected_button_id.clone(),
        };
    }
    if let Some(r) = b.list_response_message.as_option() {
        return r.title.clone().or_else(|| r.single_select_reply.as_option().and_then(|x| x.selected_row_id.clone()));
    }
    let r = b.interactive_response_message.as_option()?;
    r.body.as_option().and_then(|x| x.text.clone()).filter(|t| !t.is_empty())
}

/// The context (what is being answered) of a tapped answer, so it shows as a reply.
pub fn answer_context(msg: &wa::Message) -> Option<&wa::ContextInfo> {
    let b = msg.get_base_message();
    b.template_button_reply_message
        .as_option()
        .and_then(|r| r.context_info.as_option())
        .or_else(|| b.buttons_response_message.as_option().and_then(|r| r.context_info.as_option()))
        .or_else(|| b.list_response_message.as_option().and_then(|r| r.context_info.as_option()))
        .or_else(|| b.interactive_response_message.as_option().and_then(|r| r.context_info.as_option()))
}

/// The message that says "I tapped this one".
fn answer(ctx: wa::ContextInfo, how: Answer, index: u32, title: &str, small: &str, id: &str) -> wa::Message {
    let mut m = wa::Message::default();
    match how {
        Answer::Template => {
            let mut r = wa::message::TemplateButtonReplyMessage::default();
            r.selected_id = Some(id.to_string());
            r.selected_display_text = Some(title.to_string());
            r.selected_index = Some(index);
            r.context_info = MessageField::some(ctx);
            m.template_button_reply_message = MessageField::some(r);
        }
        Answer::Buttons => {
            use wa::message::buttons_response_message::{Response, Type};
            let mut r = wa::message::ButtonsResponseMessage::default();
            r.selected_button_id = Some(id.to_string());
            r.response = Some(Response::SelectedDisplayText(title.to_string()));
            r.r#type = Some(Type::DISPLAY_TEXT);
            r.context_info = MessageField::some(ctx);
            m.buttons_response_message = MessageField::some(r);
        }
        Answer::List => {
            use wa::message::list_response_message::{ListType, SingleSelectReply};
            let mut pick = SingleSelectReply::default();
            pick.selected_row_id = Some(id.to_string());
            let mut r = wa::message::ListResponseMessage::default();
            r.title = Some(title.to_string());
            r.description = (!small.is_empty()).then(|| small.to_string());
            r.list_type = Some(ListType::SINGLE_SELECT);
            r.single_select_reply = MessageField::some(pick);
            r.context_info = MessageField::some(ctx);
            m.list_response_message = MessageField::some(r);
        }
        Answer::Flow => {
            use wa::message::interactive_response_message as ir;
            let mut body = ir::Body::default();
            body.text = Some(title.to_string());
            let mut f = ir::NativeFlowResponseMessage::default();
            f.name = Some("menu_options".into());
            f.params_json = Some(json!({"id": id, "title": title, "description": small}).to_string());
            f.version = Some(3);
            let mut r = wa::message::InteractiveResponseMessage::default();
            r.body = MessageField::some(body);
            r.interactive_response_message = Some(ir::InteractiveResponseMessage::NativeFlowResponseMessage(Box::new(f)));
            r.context_info = MessageField::some(ctx);
            m.interactive_response_message = MessageField::some(r);
        }
    }
    m
}

/// A box as WhatsApp Business buttons.
fn buttons_message(b: &BoxMsg) -> wa::Message {
    use wa::message::interactive_message as im;
    let mut flow = im::NativeFlowMessage::default();
    flow.message_version = Some(1);
    flow.buttons = b
        .picks()
        .iter()
        .enumerate()
        .map(|(i, o)| {
            let mut x = im::native_flow_message::NativeFlowButton::default();
            x.name = Some("quick_reply".into());
            // a button shows about 20 letters
            x.button_params_json = Some(json!({"display_text": o.chars().take(24).collect::<String>(), "id": format!("k{}", i + 1)}).to_string());
            x
        })
        .collect();
    let mut m = wa::message::InteractiveMessage::default();
    if !b.title.trim().is_empty() {
        let mut h = im::Header::default();
        h.title = Some(b.title.trim().to_string());
        h.has_media_attachment = Some(false);
        m.header = MessageField::some(h);
    }
    let mut body = im::Body::default();
    body.text = Some(if b.body.trim().is_empty() { b.title.trim().to_string() } else { b.body.trim().to_string() });
    m.body = MessageField::some(body);
    if !b.footer.trim().is_empty() {
        let mut f = im::Footer::default();
        f.text = Some(b.footer.trim().to_string());
        m.footer = MessageField::some(f);
    }
    m.interactive_message = Some(Kind::NativeFlowMessage(Box::new(flow)));
    let mut msg = wa::Message::default();
    msg.interactive_message = MessageField::some(m);
    msg
}

impl WaHandle {
    /// Tap a button (or a list row) on a business message.
    pub async fn tap(&self, core: &Core, m: &Message, how: Answer, index: u32, title: &str, small: &str, id: &str) -> Result<String> {
        let ctx = self.quote_context(m, &m.chat_jid)?;
        self.send_message(core, &m.chat_jid, answer(ctx, how, index, title, small, id)).await
    }
}

impl Core {
    /// Send a message box. The id is that of the message people answer (the poll, or the text).
    pub async fn send_box(&self, actor: Actor, to: &str, b: &BoxMsg) -> Result<SendOutcome> {
        if let Some(p) = b.problem() {
            bail!("{p}");
        }
        let picks = b.picks();
        if picks.is_empty() || b.style == BoxStyle::Numbers {
            return self.send_text(actor, to, &b.text(true)).await;
        }
        if b.style == BoxStyle::Buttons && !self.cfg().biz_buttons {
            bail!("WhatsApp buttons are off. Turn them on in Settings → Chats, or send the box as a poll");
        }
        let jid = self.resolve_recipient(to)?;
        self.agent_send_gate(&actor, "send this message box")?;
        let id = if b.style == BoxStyle::Buttons {
            self.wa.send_message(self, &jid, buttons_message(b)).await?
        } else {
            let (before, question) = b.poll_parts();
            if let Some(t) = before {
                self.wa.send_text(self, &jid, &t).await?;
            }
            self.wa.send_poll(self, &jid, &question, &picks, false).await?
        };
        self.audit(&actor, "send box", &format!("to {}: {}", self.display_name(&jid), clip(&b.text(false))));
        Ok(SendOutcome::Sent { id, to: jid })
    }

    /// Tap a business message's button by its text or number (for agents).
    pub async fn tap_button(&self, actor: Actor, chat: &str, message_id: &str, pick: &str) -> Result<String> {
        self.agent_send_gate(&actor, "tap this button")?;
        let jid = self.resolve_recipient(chat)?;
        let m = self.message(&jid, message_id)?;
        let c = crate::wa::decode_raw(&m).and_then(|r| choices(&r)).ok_or_else(|| anyhow!("that message has no buttons"))?;
        // every answer the message offers, list rows included
        let mut all: Vec<(String, String, String, Answer, u32)> = Vec::new();
        for (label, t) in &c.taps {
            match t {
                Tap::Reply { id, how, index } => all.push((label.clone(), String::new(), id.clone(), *how, *index)),
                Tap::List { how, sections } => all.extend(sections.iter().flat_map(|s| &s.1).map(|(t, d, id)| (t.clone(), d.clone(), id.clone(), *how, 0))),
                _ => {}
            }
        }
        let names: Vec<String> = all.iter().map(|a| a.0.clone()).collect();
        let Some(i) = crate::desk::pick(&names, pick) else { bail!("no such button. It offers: {}", names.join(" / ")) };
        let (title, small, id, how, index) = &all[i];
        let sent = self.wa.tap(self, &m, *how, *index, title, small, id).await?;
        self.audit(&actor, "tap button", &format!("{title} in {}", self.display_name(&jid)));
        Ok(sent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_button_box_reads_back_as_choices() {
        let b = BoxMsg { title: "Hello".into(), body: "Pick one".into(), footer: "Kestrel".into(), options: vec!["Yes".into(), "No".into()], style: BoxStyle::Buttons, ..Default::default() };
        let c = choices(&buttons_message(&b)).unwrap();
        assert_eq!((c.title.as_str(), c.body.as_str(), c.footer.as_str()), ("Hello", "Pick one", "Kestrel"));
        assert_eq!(c.taps[1], ("No".into(), Tap::Reply { id: "k2".into(), how: Answer::Template, index: 1 }));
        assert_eq!(summary(&buttons_message(&b)), Some(("buttons", "Hello\nPick one".into())));
    }

    #[test]
    fn every_answer_reads_back_as_its_text() {
        for how in [Answer::Buttons, Answer::Template, Answer::List, Answer::Flow] {
            let mut ctx = wa::ContextInfo::default();
            ctx.stanza_id = Some("ABC".into());
            let m = answer(ctx, how, 1, "Opening hours", "Every day", "row-2");
            assert_eq!(summary(&m), Some(("text", "Opening hours".into())), "{how:?}");
            assert_eq!(answer_context(&m).and_then(|c| c.stanza_id.clone()).as_deref(), Some("ABC"), "{how:?}");
        }
    }

    #[test]
    fn links_calls_codes_and_lists_are_understood() {
        let f = |n: &str, p: &str| flow_button(n, p, 0);
        assert_eq!(f("cta_url", r#"{"display_text":"Shop","url":"https://a.b"}"#), Some(("Shop".into(), Tap::Url("https://a.b".into()))));
        assert_eq!(f("cta_call", r#"{"display_text":"Call us","phone_number":"+1"}"#), Some(("Call us".into(), Tap::Call("+1".into()))));
        assert_eq!(f("cta_copy", r#"{"display_text":"Copy code","copy_code":"42"}"#), Some(("Copy code".into(), Tap::Copy("42".into()))));
        assert_eq!(f("payment_info", r#"{"display_text":"Pay"}"#), None);
        assert_eq!(f("quick_reply", "not json"), None);
        let (label, tap) = f("single_select", r#"{"title":"Menu","sections":[{"title":"Food","rows":[{"title":"Pizza","description":"Hot","id":"p"}]}]}"#).unwrap();
        assert_eq!(label, "Menu");
        assert_eq!(tap, Tap::List { how: Answer::Flow, sections: vec![("Food".into(), vec![("Pizza".into(), "Hot".into(), "p".into())])] });
    }
}
