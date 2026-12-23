//! More of WhatsApp: chat lists, link previews while typing, stickers and GIFs
//! sent again, groups in common, photo/video status, status reactions and mute,
//! channel create/find/react/mute, community create and add groups, event
//! replies (RSVP), saving a contact, and the synced link-preview setting.

use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use whatsapp_rust::prelude::*;

use crate::core::{AppEvent, Core};
use crate::store::Message as StoredMessage;
use crate::wa::{SendOpts, WaHandle, decode_raw, parse_jid};

/// A custom chat list ("Work", "Family"…), synced with the phone.
#[derive(Clone, Debug, Default)]
pub struct ChatList {
    pub id: String,
    pub name: String,
    pub chats: Vec<String>,
}

/// What a link looks like: fetched from the page while you type it.
#[derive(Clone, Debug, Default)]
pub struct LinkPreview {
    pub url: String,
    pub title: String,
    pub description: String,
    /// Small JPEG.
    pub thumb: Vec<u8>,
}

/// The first link in `text`, as typed.
pub fn first_link(text: &str) -> Option<String> {
    text.split_whitespace()
        .map(|w| w.trim_matches(|c: char| matches!(c, '(' | ')' | '<' | '>' | '"' | '\'' | ',' | '.' | '!' | '?')))
        .find(|w| (w.starts_with("http://") || w.starts_with("https://") || w.starts_with("www.")) && w.len() > 10 && w.contains('.'))
        .map(str::to_string)
}

/// Fetch a page's title, description and picture (Open Graph tags), like WhatsApp does
/// before sending a link. Blocking: run it off the UI thread.
pub fn fetch_preview(link: &str) -> Result<LinkPreview> {
    let url = if link.starts_with("http") { link.to_string() } else { format!("https://{link}") };
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(8)))
        .max_redirects(5)
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) Kestrel link preview")
        .build()
        .into();
    let mut resp = agent.get(&url).header("Accept", "text/html,application/xhtml+xml").call()?;
    let ctype = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_lowercase();
    if !ctype.is_empty() && !ctype.contains("html") {
        bail!("not a web page");
    }
    let html = resp.body_mut().with_config().limit(768 * 1024).read_to_string().unwrap_or_default();
    let head = match html.find("</head>") {
        Some(i) => &html[..i],
        None => {
            let mut end = html.len().min(256 * 1024);
            while !html.is_char_boundary(end) {
                end -= 1;
            }
            &html[..end]
        }
    };
    let meta = |names: &[&str]| -> Option<String> {
        for tag in head.split('<').filter(|t| t.get(..4).is_some_and(|x| x.eq_ignore_ascii_case("meta"))) {
            let key = attr(tag, "property").or_else(|| attr(tag, "name")).unwrap_or_default().to_lowercase();
            if names.contains(&key.as_str()) {
                if let Some(v) = attr(tag, "content").filter(|v| !v.trim().is_empty()) {
                    return Some(unescape(v.trim()));
                }
            }
        }
        None
    };
    let title = meta(&["og:title", "twitter:title"]).or_else(|| {
        // ASCII-only lowercasing keeps byte offsets valid in `head`.
        let lower = head.to_ascii_lowercase();
        let s = lower.find("<title")?;
        let s = s + lower[s..].find('>')? + 1;
        let e = s + lower[s..].find("</title")?;
        Some(unescape(head[s..e].trim()))
    });
    let description = meta(&["og:description", "twitter:description", "description"]).unwrap_or_default();
    let title = title.unwrap_or_default();
    if title.is_empty() && description.is_empty() {
        bail!("no preview");
    }
    let mut thumb = Vec::new();
    if let Some(img) = meta(&["og:image", "og:image:url", "twitter:image", "og:image:secure_url"]) {
        let img_url = absolute(&url, &img);
        if let Ok(mut r) = agent.get(&img_url).call() {
            if let Ok(bytes) = r.body_mut().with_config().limit(4 * 1024 * 1024).read_to_vec() {
                if let Ok(pic) = image::load_from_memory(&bytes) {
                    let pic = pic.thumbnail(300, 300);
                    let _ = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut thumb, 75).encode_image(&pic.to_rgb8());
                }
            }
        }
    }
    Ok(LinkPreview { url: link.to_string(), title: clip(&title, 140), description: clip(&description, 240), thumb })
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { s.chars().take(n - 1).collect::<String>() + "…" }
}

fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find(name) {
        let at = from + i;
        from = at + name.len();
        let before_ok = at == 0 || lower.as_bytes()[at - 1].is_ascii_whitespace();
        let rest = lower[from..].trim_start();
        if !before_ok || !rest.starts_with('=') {
            continue;
        }
        let start = tag.len() - rest.len() + 1;
        let v = tag[start..].trim_start();
        let q = v.chars().next()?;
        return if q == '"' || q == '\'' {
            v[1..].find(q).map(|e| v[1..1 + e].to_string())
        } else {
            Some(v.split(|c: char| c.is_whitespace() || c == '>' || c == '/').next().unwrap_or("").to_string())
        };
    }
    None
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let window: String = rest.chars().take(12).collect();
        let Some(end) = window.find(';') else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..end];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" => Some(' '),
            e if e.starts_with("#x") || e.starts_with("#X") => u32::from_str_radix(&e[2..], 16).ok().and_then(char::from_u32),
            e if e.starts_with('#') => e[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn absolute(page: &str, link: &str) -> String {
    if link.starts_with("http://") || link.starts_with("https://") {
        return link.to_string();
    }
    let scheme_end = page.find("://").map(|i| i + 3).unwrap_or(0);
    if let Some(rest) = link.strip_prefix("//") {
        return format!("{}{rest}", &page[..scheme_end]);
    }
    let host_end = page[scheme_end..].find('/').map(|i| scheme_end + i).unwrap_or(page.len());
    if link.starts_with('/') {
        format!("{}{link}", &page[..host_end])
    } else {
        let dir_end = page.rfind('/').filter(|&i| i >= host_end).unwrap_or(host_end);
        format!("{}/{link}", &page[..dir_end])
    }
}

/// "https://whatsapp.com/channel/ABC" or just "ABC" → "ABC".
pub fn channel_invite_code(s: &str) -> Option<String> {
    let s = s.trim().trim_end_matches('/');
    let code = s.rsplit('/').next()?.split('?').next()?;
    (code.len() >= 10 && code.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')).then(|| code.to_string())
}

impl WaHandle {
    // ---------------- chat lists

    pub async fn lists(&self, core: &Core) -> Result<Vec<ChatList>> {
        let client = self.client()?;
        let view = client.labels().view().await.map_err(|e| anyhow!("{e}"))?;
        Ok(view
            .labels
            .iter()
            .filter(|l| l.is_custom() && l.is_active != Some(false) && !l.name.trim().is_empty())
            .map(|l| ChatList {
                id: l.id.clone(),
                name: l.name.clone(),
                chats: view.chats_for_label(&l.id).map(|j| core.canon(&j.to_non_ad_string())).collect(),
            })
            .collect())
    }

    /// A new list with these chats. Returns its id.
    pub async fn create_list(&self, core: &Core, name: &str, chats: &[String]) -> Result<String> {
        let name = name.trim();
        if name.is_empty() {
            bail!("the list needs a name");
        }
        let client = self.client()?;
        let all = client.labels().view_all().await.map_err(|e| anyhow!("{e}"))?;
        let id = (all.labels.iter().filter_map(|l| l.id.parse::<u64>().ok()).max().unwrap_or(0) + 1).to_string();
        client.labels().write_label(&whatsapp_rust::ChatLabel::custom(id.clone(), name)).await.map_err(|e| anyhow!("{e}"))?;
        for c in chats {
            client.labels().add_chat_label(&id, &parse_jid(c)?).await.map_err(|e| anyhow!("{e}"))?;
        }
        core.emit(AppEvent::ChatsChanged);
        Ok(id)
    }

    pub async fn set_in_list(&self, core: &Core, list: &str, chat: &str, on: bool) -> Result<()> {
        let client = self.client()?;
        let j = parse_jid(chat)?;
        if on { client.labels().add_chat_label(list, &j).await } else { client.labels().remove_chat_label(list, &j).await }.map_err(|e| anyhow!("{e}"))?;
        core.emit(AppEvent::ChatsChanged);
        Ok(())
    }

    pub async fn rename_list(&self, list: &str, name: &str) -> Result<()> {
        let client = self.client()?;
        let all = client.labels().view_all().await.map_err(|e| anyhow!("{e}"))?;
        let mut label = all.label(list).cloned().ok_or_else(|| anyhow!("this list no longer exists"))?;
        label.name = name.trim().to_string();
        client.labels().write_label(&label).await.map_err(|e| anyhow!("{e}"))
    }

    pub async fn delete_list(&self, list: &str) -> Result<()> {
        let client = self.client()?;
        client.labels().delete_label(list).await.map_err(|e| anyhow!("{e}"))
    }

    // ---------------- sending

    /// Text with the link's preview card (title, description, picture).
    pub async fn send_text_preview(&self, core: &Core, jid: &str, text: &str, p: &LinkPreview) -> Result<String> {
        let mut ext = wa::message::ExtendedTextMessage::default();
        ext.text = Some(text.to_string());
        ext.matched_text = Some(p.url.clone());
        ext.title = Some(p.title.clone());
        if !p.description.is_empty() {
            ext.description = Some(p.description.clone());
        }
        if !p.thumb.is_empty() {
            ext.jpeg_thumbnail = Some(p.thumb.clone());
        }
        ext.preview_type = Some(wa::message::extended_text_message::PreviewType::NONE);
        let mut msg = wa::Message::default();
        msg.extended_text_message = MessageField::some(ext);
        self.send_message(core, jid, msg).await
    }

    /// Send a sticker or GIF you have (received or sent) again, as new — not "Forwarded".
    /// `quote`: the message it answers.
    pub async fn send_again(&self, core: &Core, to: &str, m: &StoredMessage, quote: Option<&StoredMessage>) -> Result<String> {
        let raw = decode_raw(m).ok_or_else(|| anyhow!("this one can't be sent again"))?;
        let base = raw.get_base_message();
        let mut msg = wa::Message::default();
        if let Some(s) = base.sticker_message.as_option() {
            let mut s = s.clone();
            s.context_info = MessageField::none();
            msg.sticker_message = MessageField::some(s);
        } else if let Some(v) = base.video_message.as_option() {
            let mut v = v.clone();
            v.context_info = MessageField::none();
            v.caption = None;
            msg.video_message = MessageField::some(v);
        } else {
            bail!("only stickers and GIFs can be sent again");
        }
        if let Some(q) = quote {
            msg.set_context_info(self.quote_context(q, to)?);
        }
        self.send_message(core, to, msg).await
    }

    // ---------------- people and groups

    /// Groups you share with `jid` (name and id).
    pub async fn groups_in_common(&self, core: &Core, jid: &str) -> Result<Vec<(String, String)>> {
        let client = self.client()?;
        let target = core.canon(jid);
        let number = target.split('@').next().unwrap_or_default().to_string();
        let ids: Vec<Jid> = client.groups().list_participating().await.map_err(|e| anyhow!("{e}"))?.into_iter().map(|g| g.id).collect();
        let mut out = Vec::new();
        for chunk in ids.chunks(200) {
            let metas = client.groups().fetch_metadata_batch(chunk).await.map_err(|e| anyhow!("{e}"))?;
            for r in metas {
                if let whatsapp_rust::GroupMetadataResult::Found(meta) = r {
                    let hit = meta.participants.iter().any(|p| {
                        let pn = p.phone_number.as_ref().unwrap_or(&p.jid).to_non_ad_string();
                        let c = core.canon(&pn);
                        c == target || c.split('@').next() == Some(number.as_str()) || core.canon(&p.jid.to_non_ad_string()) == target
                    });
                    if hit && !meta.is_parent_group {
                        let id = meta.id.to_non_ad_string();
                        let name = meta.subject.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| core.display_name(&id));
                        out.push((id, name));
                    }
                }
            }
        }
        out.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
        Ok(out)
    }

    /// Save a number as a contact (synced to the phone's address book).
    pub async fn save_contact(&self, core: &Core, jid: &str, first: &str, last: &str) -> Result<()> {
        let client = self.client()?;
        let full = format!("{} {}", first.trim(), last.trim()).trim().to_string();
        if full.is_empty() {
            bail!("enter a name");
        }
        let j = parse_jid(&core.canon(jid))?;
        client
            .chat_actions()
            .save_contact(&j, Some(full.clone()), (!first.trim().is_empty()).then(|| first.trim().to_string()), true)
            .await
            .map_err(|e| anyhow!("{e}"))?;
        core.store.upsert_contact(&j.to_non_ad_string(), Some(&full), None)?;
        core.emit(AppEvent::ChatsChanged);
        Ok(())
    }

    // ---------------- status

    /// Post a photo or video to your status, for the people the status privacy allows.
    pub async fn post_media_status(&self, core: &Core, path: &std::path::Path, caption: &str) -> Result<()> {
        let client = self.client()?;
        let msg = self.media_message(path, caption, SendOpts::default()).await?;
        if msg.image_message.is_unset() && msg.video_message.is_unset() {
            bail!("only photos and videos can be posted to status");
        }
        let (audience, opts) = self.status_audience(core)?;
        let res = client.status().send_raw(msg.clone(), &audience, opts).await.map_err(|e| anyhow!("{e}"))?;
        let me = client.pn().map(|j| j.to_non_ad_string()).unwrap_or_default();
        crate::wa::store_own(core, "status@broadcast", &res.message_id.to_string(), &me, &msg);
        Ok(())
    }

    /// React to someone's status update (only they see it).
    pub async fn react_status(&self, status: &StoredMessage, emoji: &str) -> Result<()> {
        let client = self.client()?;
        let poster = parse_jid(&status.sender)?;
        let mut key = wa::MessageKey::default();
        key.remote_jid = Some("status@broadcast".into());
        key.from_me = Some(false);
        key.id = Some(status.id.clone());
        key.participant = Some(status.sender.clone());
        let mut r = wa::message::ReactionMessage::default();
        r.key = MessageField::some(key);
        r.text = Some(emoji.to_string());
        r.sender_timestamp_ms = Some(chrono::Utc::now().timestamp_millis());
        let mut msg = wa::Message::default();
        msg.reaction_message = MessageField::some(r);
        client.status().send_raw(msg, &[poster], Default::default()).await.map_err(|e| anyhow!("{e}"))?;
        Ok(())
    }

    /// Hide (or show again) someone's status updates, synced with the phone.
    pub async fn mute_status(&self, core: &Core, jid: &str, on: bool) -> Result<()> {
        let client = self.client()?;
        client.chat_actions().set_user_status_mute(&parse_jid(jid)?, on).await.map_err(|e| anyhow!("{e}"))?;
        core.store.set_chat_flag(jid, "status_muted", on as i64)?;
        core.emit(AppEvent::ChatsChanged);
        Ok(())
    }

    // ---------------- channels

    pub async fn create_channel(&self, name: &str, description: &str) -> Result<String> {
        let client = self.client()?;
        let d = description.trim();
        let meta = client.newsletter().create(name.trim(), (!d.is_empty()).then_some(d)).await.map_err(|e| anyhow!("{e}"))?;
        Ok(meta.jid.to_string())
    }

    /// Look up a channel from its link (whatsapp.com/channel/…).
    pub async fn find_channel(&self, link: &str) -> Result<crate::features::Channel> {
        let client = self.client()?;
        let code = channel_invite_code(link).ok_or_else(|| anyhow!("paste a channel link, like whatsapp.com/channel/…"))?;
        let n = client.newsletter().get_metadata_by_invite(&code).await.map_err(|e| anyhow!("{e}"))?;
        Ok(crate::features::channel_from(n))
    }

    pub async fn follow_channel(&self, jid: &str) -> Result<()> {
        let client = self.client()?;
        client.newsletter().join(&parse_jid(jid)?).await.map_err(|e| anyhow!("{e}"))?;
        Ok(())
    }

    pub async fn mute_channel(&self, jid: &str, on: bool) -> Result<()> {
        let client = self.client()?;
        client.newsletter().set_follower_mute(&parse_jid(jid)?, on).await.map_err(|e| anyhow!("{e}"))
    }

    /// React to a channel update ("" removes your reaction).
    pub async fn react_channel(&self, jid: &str, server_id: u64, emoji: &str) -> Result<()> {
        let client = self.client()?;
        client.newsletter().send_reaction_raw(&parse_jid(jid)?, server_id, emoji).await.map_err(|e| anyhow!("{e}"))?;
        Ok(())
    }

    // ---------------- communities

    pub async fn create_community(&self, core: &Core, name: &str, description: &str) -> Result<String> {
        use whatsapp_rust::wacore::iq::groups::GroupDescription;
        let client = self.client()?;
        let mut opts = whatsapp_rust::CreateCommunityOptions::new(name.trim()).map_err(|e| anyhow!("{e}"))?;
        if !description.trim().is_empty() {
            opts = opts.with_description(GroupDescription::new(description.trim()).map_err(|e| anyhow!("{e}"))?);
        }
        let res = client.community().create(opts).await.map_err(|e| anyhow!("{e}"))?;
        let id = res.metadata.id.to_non_ad_string();
        let _ = core.store.upsert_chat_meta(&id, Some(name.trim()), None, None, None, None);
        core.emit(AppEvent::ChatsChanged);
        Ok(id)
    }

    /// Put existing groups (you admin) into a community.
    pub async fn add_groups_to_community(&self, community: &str, groups: &[String]) -> Result<()> {
        let client = self.client()?;
        let jids: Vec<Jid> = groups.iter().map(|g| parse_jid(g)).collect::<Result<_>>()?;
        client.community().link_subgroups(parse_jid(community)?, &jids).await.map_err(|e| anyhow!("{e}"))?;
        Ok(())
    }

    /// Join one of a community's groups. True when joined, false when the
    /// group asks admins to approve new members (the request has been sent).
    pub async fn join_community_group(&self, core: &Core, community: &str, group: &str) -> Result<bool> {
        let client = self.client()?;
        match client.community().join_subgroup(parse_jid(community)?, parse_jid(group)?).await {
            Ok(_) => {
                core.emit(AppEvent::ChatsChanged);
                Ok(true)
            }
            Err(whatsapp_rust::features::CommunityError::MembershipApprovalRequired(_)) => Ok(false),
            Err(e) => Err(anyhow!("{e}")),
        }
    }

    /// Everyone in a community's groups: JID and display name, sorted by name.
    pub async fn community_members(&self, core: &Core, community: &str) -> Result<Vec<(String, String)>> {
        let client = self.client()?;
        let people = client.community().get_linked_groups_participants(parse_jid(community)?).await.map_err(|e| anyhow!("{e}"))?;
        let mut out: Vec<(String, String)> = people
            .iter()
            .map(|p| {
                let j = core.canon(&p.phone_number.as_ref().unwrap_or(&p.jid).to_non_ad_string());
                let name = core.display_name(&j);
                (j, name)
            })
            .collect();
        out.sort_by_key(|(_, n)| n.to_lowercase());
        out.dedup_by(|a, b| a.0 == b.0);
        Ok(out)
    }

    // ---------------- events

    /// Going (1), not going (2) or maybe (3) to an event.
    pub async fn respond_event(&self, core: &Core, event: &StoredMessage, answer: u8) -> Result<()> {
        use whatsapp_rust::EventResponseType as R;
        let client = self.client()?;
        let raw = decode_raw(event).ok_or_else(|| anyhow!("this event arrived before Kestrel kept originals"))?;
        let secret = raw
            .message_context_info
            .as_option()
            .and_then(|c| c.message_secret.clone())
            .ok_or_else(|| anyhow!("you can't reply to this event from here"))?;
        let creator: Jid = if event.from_me {
            client.pn().map(|j| j.to_non_ad()).ok_or_else(|| anyhow!("own number unknown"))?
        } else if event.chat_jid.ends_with("@g.us") {
            parse_jid(&event.sender)?
        } else {
            parse_jid(&event.chat_jid)?
        };
        let response = match answer {
            1 => R::GOING,
            2 => R::NOT_GOING,
            _ => R::MAYBE,
        };
        client
            .events()
            .respond_raw(parse_jid(&event.chat_jid)?, &event.id, &creator, &secret, response, None)
            .await
            .map_err(|e| anyhow!("{e}"))?;
        let label = match answer {
            1 => "going",
            2 => "not_going",
            _ => "maybe",
        };
        core.store.set_vote(&event.chat_jid, &event.id, "me", &[label.to_string()])?;
        core.emit(AppEvent::ChatsChanged);
        Ok(())
    }

    // ---------------- settings

    /// WhatsApp's "Disable link previews" (synced to your other devices).
    pub async fn set_link_previews(&self, on: bool) -> Result<()> {
        let client = self.client()?;
        client.app_state_settings().set_link_previews_disabled(!on).await.map_err(|e| anyhow!("{e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_and_tags() {
        assert_eq!(first_link("see https://example.com/a?b=1, ok").as_deref(), Some("https://example.com/a?b=1"));
        assert_eq!(first_link("www.example.org.").as_deref(), Some("www.example.org"));
        assert_eq!(first_link("nothing here"), None);
        let t = r#"meta property="og:title" content="Tom &amp; Jerry &#8211; Fun" /"#;
        assert_eq!(attr(t, "content").map(|v| unescape(&v)).as_deref(), Some("Tom & Jerry – Fun"));
        assert_eq!(attr(r#"meta name=description content=hello>"#, "content").as_deref(), Some("hello"));
        assert_eq!(absolute("https://a.com/x/y.html", "/img.png"), "https://a.com/img.png");
        assert_eq!(absolute("https://a.com/x/y.html", "img.png"), "https://a.com/x/img.png");
        assert_eq!(absolute("https://a.com", "//cdn.b.com/i.jpg"), "https://cdn.b.com/i.jpg");
        assert_eq!(channel_invite_code("https://whatsapp.com/channel/0029VaABCdefGHIjkl12").as_deref(), Some("0029VaABCdefGHIjkl12"));
    }
}
