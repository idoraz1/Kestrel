//! Claude inside Kestrel: summaries, reply suggestions, translation, rewriting,
//! and the replies written by AI automations.
//!
//! Nothing is sent to Claude unless the user asks (a button) or has switched on
//! an automation rule that uses AI. Credentials: the key saved in Settings, or
//! else whatever the SDK finds (`ANTHROPIC_API_KEY`, or an `ant auth login` sign-in).

use anyhow::{Result, anyhow, bail};
use anthropic::Client;
use anthropic::types::beta::messages::{
    BetaEffortLevel, BetaFallbacksParam, BetaMessageParam, BetaOutputConfig, MessageCreateParams,
};

use crate::core::Core;
use crate::store::Message;

pub const DEFAULT_MODEL: &str = "claude-opus-5-5";

/// Models offered in Settings: (id, label).
pub const MODELS: [(&str, &str); 3] = [
    ("claude-opus-5-5", "Claude Opus 5.5 (best)"),
    ("claude-sonnet-5-5", "Claude Sonnet 5.5 (balanced)"),
    ("claude-haiku-5-5", "Claude Haiku 5.5 (fastest, cheapest)"),
];

fn client(core: &Core) -> Result<Client> {
    let key = core.cfg().ai_api_key.trim().to_string();
    let c = if key.is_empty() { Client::from_env() } else { Client::new(key) };
    c.map_err(|e| anyhow!("Claude: {e}"))
}

/// What went wrong, in words a person can use.
fn say(e: anthropic::CallError) -> anyhow::Error {
    match e {
        anthropic::CallError::Request(anthropic::error::RequestError::MissingCredentials { .. }) => {
            anyhow!("Claude isn't set up yet. Add your key on the AI page, under Claude")
        }
        e => anyhow!("Claude: {e}"),
    }
}

/// One request to Claude: a system prompt and a user turn; returns the reply text.
pub async fn complete(core: &Core, system: &str, user: String, max_tokens: i64) -> Result<String> {
    let cfg = core.cfg();
    let model = if cfg.ai_model.trim().is_empty() { DEFAULT_MODEL.to_string() } else { cfg.ai_model.clone() };
    let mut params = MessageCreateParams::new(model.as_str(), [BetaMessageParam::user(user)], max_tokens)
        .system(system.to_string())
        // Quick, interactive tasks: low effort keeps answers fast.
        .output_config(BetaOutputConfig::new().effort(BetaEffortLevel::Low));
    if model != "claude-haiku-5-5" {
        // If a safety classifier declines, let the API retry on a suitable model.
        params = params.add_beta("server-side-fallback-2026-07-01").fallbacks(BetaFallbacksParam::Default);
    }
    let msg = client(core)?.beta().messages().create(params).await.map_err(say)?;
    if msg.stop_reason.as_ref().is_some_and(|r| format!("{r:?}").contains("Refusal")) {
        bail!("Claude declined this request");
    }
    let text = msg.text().trim().to_string();
    if text.is_empty() {
        bail!("Claude returned an empty answer");
    }
    Ok(text)
}

/// The conversation as plain lines for a prompt ("Name: text"), oldest first.
pub fn transcript(core: &Core, msgs: &[Message]) -> String {
    let mut out = String::new();
    for m in msgs {
        if m.deleted || m.kind == "system" {
            continue;
        }
        let who = if m.from_me {
            "Me".to_string()
        } else if !m.sender_name.is_empty() {
            m.sender_name.clone()
        } else {
            core.display_name(&m.sender)
        };
        let body = if m.text.is_empty() { format!("[{}]", m.kind) } else { m.text.replace('\n', " ") };
        let when = chrono::DateTime::from_timestamp(m.ts, 0)
            .map(|t| crate::clock::here(t).format("%d/%m %H:%M").to_string())
            .unwrap_or_default();
        out.push_str(&format!("[{when}] {who}: {body}\n"));
    }
    out
}

fn lang_name(code: &str) -> &'static str {
    if code == "he" { "Hebrew" } else { "English" }
}

pub async fn summarize(core: &Core, chat_name: &str, msgs: Vec<Message>, lang: &str) -> Result<String> {
    let system = format!(
        "You summarize WhatsApp conversations for the user (\"Me\"). Write in {}. Be brief: a few short bullet points \
         with the main topics, decisions, open questions and anything the user needs to answer or do. No preamble.",
        lang_name(lang)
    );
    let user = format!("Chat: {chat_name}\n\n<conversation>\n{}</conversation>", transcript(core, &msgs));
    complete(core, &system, user, 2000).await
}

/// Three short reply options, one per line.
pub async fn suggest_replies(core: &Core, chat_name: &str, msgs: Vec<Message>) -> Result<Vec<String>> {
    let system = "You help the user (\"Me\") answer a WhatsApp chat. Suggest exactly 3 different short replies the user \
                  could send next, in the same language and tone the user uses in this chat. Output only the 3 replies, \
                  one per line, with no numbering, quotes or commentary.";
    let user = format!("Chat: {chat_name}\n\n<conversation>\n{}</conversation>", transcript(core, &msgs));
    let text = complete(core, system, user, 800).await?;
    Ok(text
        .lines()
        .map(|l| l.trim().trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-' || c == ')' || c == '•').trim().trim_matches('"').to_string())
        .filter(|l| !l.is_empty())
        .take(3)
        .collect())
}

pub async fn translate(core: &Core, text: &str, lang: &str) -> Result<String> {
    let system = format!(
        "Translate the user's WhatsApp message into {}. If it is already in {}, translate it into English instead. \
         Output only the translation.",
        lang_name(lang),
        lang_name(lang)
    );
    complete(core, &system, text.to_string(), 1500).await
}

/// Rewrite a draft. `how` is one of the composer actions.
pub async fn rewrite(core: &Core, draft: &str, how: &str) -> Result<String> {
    let task = match how {
        "shorter" => "Make it shorter while keeping the meaning.",
        "friendly" => "Make it warmer and friendlier.",
        "formal" => "Make it more formal and polite.",
        "fix" => "Fix spelling, grammar and punctuation only. Change nothing else.",
        "en" => "Translate it into English.",
        "he" => "Translate it into Hebrew.",
        _ => "Improve the wording so it reads clearly and naturally.",
    };
    let system = format!(
        "You edit a WhatsApp message the user is about to send. {task} Keep the user's language unless asked to \
         translate, keep emoji and WhatsApp formatting (*bold*, _italic_). Output only the new message."
    );
    complete(core, &system, draft.to_string(), 1500).await
}

/// What Claude wants to do at its turn in a flow.
pub enum FlowReply {
    Say(String),
    Nothing,
    /// They asked for a person, or it can't help.
    Person,
}

/// Claude's turn in a flow you built.
pub async fn flow_reply(core: &Core, instructions: &str, chat_name: &str, msgs: Vec<Message>) -> Result<FlowReply> {
    let how = format!(
        "{instructions}\n\nIf they ask for a human, or you can't help with what they need, output exactly HUMAN instead of a reply."
    );
    Ok(match auto_reply(core, &how, chat_name, msgs).await? {
        None => FlowReply::Nothing,
        Some(t) if t.trim().trim_end_matches('.') == "HUMAN" => FlowReply::Person,
        Some(t) => FlowReply::Say(t),
    })
}

/// The reply for an AI automation rule, or `None` when no reply is needed.
pub async fn auto_reply(core: &Core, instructions: &str, chat_name: &str, msgs: Vec<Message>) -> Result<Option<String>> {
    let system = format!(
        "You answer WhatsApp messages on behalf of the user (\"Me\") while they are busy. Follow the user's \
         instructions below. Reply in the language of the last message, briefly, like a person texting. Never \
         invent facts, prices, promises or appointments; if you don't know, say the user will get back to them. \
         If the last message needs no answer (for example \"ok\", \"thanks\", an emoji), output exactly SKIP. \
         Output only the reply text.\n\n<instructions>\n{instructions}\n</instructions>"
    );
    let user = format!("Chat: {chat_name}\n\n<conversation>\n{}</conversation>", transcript(core, &msgs));
    let text = complete(core, &system, user, 1000).await?;
    Ok((text.trim() != "SKIP").then_some(text))
}
