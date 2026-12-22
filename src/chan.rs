//! Channels like WhatsApp's: the followed list with pictures, follower counts,
//! the last update and unread count; updates stored as messages (under the
//! channel's JID) so they show as real bubbles with photos, videos, links and
//! polls; reaction counts, views and forwards per update.

use std::collections::HashMap;

use anyhow::{Result, anyhow};
use futures::StreamExt;
use whatsapp_rust::prelude::*;

use crate::core::{AppEvent, Core};
use crate::features::Channel;
use crate::store::NewMessage;
use crate::wa::{WaHandle, extract, parse_jid};

/// What WhatsApp shows under a channel update.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct PostMeta {
    /// The server's id for the update: reactions refer to it.
    pub server_id: u64,
    /// Emoji and how many people chose it, most first.
    pub reactions: Vec<(String, u64)>,
    pub views: Option<u64>,
    pub forwards: Option<u64>,
}

impl PostMeta {
    pub fn total(&self) -> u64 {
        self.reactions.iter().map(|(_, n)| n).sum()
    }
}

/// 1234 → "1.2K", 2500000 → "2.5M", like WhatsApp's counts.
pub fn compact(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => trim_zero(n as f64 / 1_000.0, "K"),
        _ => trim_zero(n as f64 / 1_000_000.0, "M"),
    }
}

fn trim_zero(v: f64, unit: &str) -> String {
    if v >= 100.0 {
        format!("{}{unit}", v.floor() as u64)
    } else {
        let s = format!("{:.1}", (v * 10.0).floor() / 10.0);
        format!("{}{unit}", s.trim_end_matches(".0"))
    }
}

impl WaHandle {
    /// Followed channels with full details. The list call leaves follower counts
    /// out, so those come from each channel's own details (a few at a time).
    pub async fn channels_full(&self, core: &Core) -> Result<Vec<Channel>> {
        let mut list = self.channels().await?;
        let need: Vec<String> = list.iter().filter(|c| c.followers == 0 || c.invite.is_empty()).map(|c| c.jid.clone()).collect();
        let found: Vec<Channel> = futures::stream::iter(need)
            .map(|j| async move { self.channel_meta(&j).await.ok() })
            .buffer_unordered(4)
            .filter_map(|x| async move { x })
            .collect()
            .await;
        for f in found {
            if let Some(c) = list.iter_mut().find(|c| c.jid == f.jid) {
                c.followers = f.followers;
                if c.invite.is_empty() {
                    c.invite = f.invite;
                }
                if c.picture.is_empty() {
                    c.picture = f.picture;
                }
                if c.created == 0 {
                    c.created = f.created;
                }
                if c.description.is_empty() {
                    c.description = f.description;
                }
            }
        }
        // Names for the stored rows, newest update first like the chat list.
        for c in &list {
            let _ = core.store.upsert_chat_meta(&c.jid, Some(&c.name), None, None, None, None);
            let _ = core.store.set_muted(&c.jid, if c.muted { -1 } else { 0 });
        }
        let order: HashMap<String, i64> = list.iter().map(|c| (c.jid.clone(), core.store.get_chat(&c.jid).ok().flatten().map(|x| x.last_ts).unwrap_or(0))).collect();
        list.sort_by_key(|c| std::cmp::Reverse(order.get(&c.jid).copied().unwrap_or(0)));
        Ok(list)
    }

    /// Fetch a channel's latest updates and keep them as messages. New updates
    /// count as unread (except the first time a channel is fetched).
    /// Returns reaction counts and views by message id.
    pub async fn sync_channel(&self, core: &Core, jid: &str, count: u32) -> Result<HashMap<String, PostMeta>> {
        let client = self.client()?;
        let posts = client.newsletter().get_messages(parse_jid(jid)?, count, None).await.map_err(|e| anyhow!("{e}"))?;
        let first = core.store.get_chat(jid)?.is_none_or(|c| c.last_ts == 0);
        let name = core.display_name(jid);
        let mut meta = HashMap::new();
        let mut rows: Vec<(String, String, Vec<u8>, i64, bool, &'static str, bool)> = Vec::new();
        for p in &posts {
            let Some(msg) = p.message.as_ref() else { continue };
            let Some(x) = extract(msg) else { continue };
            let id = p.message_id.as_ref().map(|m| m.to_string()).unwrap_or_else(|| p.server_id.to_string());
            let mut reactions: Vec<(String, u64)> = p.reactions.iter().filter(|r| r.count > 0).map(|r| (r.code.clone(), r.count)).collect();
            reactions.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
            meta.insert(id.clone(), PostMeta { server_id: p.server_id, reactions, views: p.views_count, forwards: p.forwards_count });
            rows.push((id, x.text, msg.encode_to_vec(), p.timestamp as i64, p.is_sender, x.kind, x.forwarded));
        }
        let news: Vec<NewMessage<'_>> = rows
            .iter()
            .map(|(id, text, raw, ts, mine, kind, fwd)| NewMessage {
                chat_jid: jid,
                id,
                sender: jid,
                sender_name: &name,
                from_me: *mine,
                ts: *ts,
                kind,
                text,
                raw,
                forwarded: *fwd,
                ..Default::default()
            })
            .collect();
        let added = core.store.insert_messages(&news, !first)?;
        if added > 0 {
            core.emit(AppEvent::ChatsChanged);
        }
        Ok(meta)
    }
}

#[cfg(test)]
mod tests {
    use super::compact;

    #[test]
    fn counts_like_whatsapp() {
        assert_eq!(compact(7), "7");
        assert_eq!(compact(999), "999");
        assert_eq!(compact(1000), "1K");
        assert_eq!(compact(1250), "1.2K");
        assert_eq!(compact(15_890), "15.8K");
        assert_eq!(compact(250_000), "250K");
        assert_eq!(compact(2_500_000), "2.5M");
        assert_eq!(compact(31_000_000), "31M");
    }
}
