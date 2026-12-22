//! What people who run a group or a channel do in WhatsApp (photo, join requests, member
//! tags, reports, channel details and updates), plus three small things the phone has to help
//! with: files that expired on WhatsApp's servers, calls made on the phone, and usernames.

use std::path::Path;

use anyhow::{Result, anyhow, bail};
use whatsapp_rust::prelude::*;
use whatsapp_rust::waproto::whatsapp as wa;
use whatsapp_rust::{MediaRetryResult, MediaReuploadError, MediaReuploadRequest, MemberLinkMode, MessageId, MessageRef, NewsletterMessageRef, TextStatusExpiry, UsernameLookup};

use crate::core::{AppEvent, Core};
use crate::store::{Call, Message as StoredMessage};
use crate::wa::{WaHandle, parse_jid};

/// Someone waiting for an admin to let them into a group.
#[derive(Clone, Debug, serde::Serialize)]
pub struct JoinRequest {
    pub jid: String,
    pub name: String,
    pub ts: i64,
}

/// A message members reported to the group's admins.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Reported {
    pub message_id: String,
    pub by: Vec<String>,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Follower {
    pub jid: String,
    pub name: String,
    /// owner, admin or subscriber.
    pub role: String,
}

pub const PHONE_LOST_FILE: &str = "This file is no longer on WhatsApp's servers, and your phone doesn't have it either.";
pub const PHONE_SILENT: &str = "This file is no longer on WhatsApp's servers. Kestrel asked your phone for it, but the phone didn't answer. Open WhatsApp on your phone and try again.";
pub const NEEDS_KEY: &str = "This username is protected. Ask for its key and type it after the name, like @name 1234.";

/// The middle square of a picture as a JPEG, the way profile photos are sent.
pub fn square_jpeg(path: &Path) -> Result<Vec<u8>> {
    let img = image::open(path).map_err(|e| anyhow!("not a readable image: {e}"))?;
    let side = img.width().min(img.height());
    let sq = img.crop_imm((img.width() - side) / 2, (img.height() - side) / 2, side, side).resize(640, 640, image::imageops::FilterType::Lanczos3);
    let mut jpeg = Vec::new();
    sq.to_rgb8().write_to(&mut std::io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg)?;
    Ok(jpeg)
}

impl WaHandle {
    // ------------------------------------------------------------ groups

    /// Change a group's photo, or remove it (None).
    pub async fn set_group_photo(&self, core: &Core, jid: &str, photo: Option<&Path>) -> Result<()> {
        let client = self.client()?;
        let g = parse_jid(jid)?;
        match photo {
            Some(p) => client.groups().set_profile_picture(g, square_jpeg(p)?).await,
            None => client.groups().remove_profile_picture(g).await,
        }
        .map_err(|e| anyhow!("{e}"))?;
        self.forget_avatar(core, jid);
        Ok(())
    }

    /// People waiting to be let in (groups where admins approve new members).
    pub async fn join_requests(&self, core: &Core, jid: &str) -> Result<Vec<JoinRequest>> {
        let client = self.client()?;
        let list = client.groups().get_membership_requests(parse_jid(jid)?).await.map_err(|e| anyhow!("{e}"))?;
        Ok(list
            .into_iter()
            .map(|r| {
                let jid = core.canon(&r.jid.to_non_ad_string());
                JoinRequest { name: core.display_name(&jid), jid, ts: r.request_time.unwrap_or(0) as i64 }
            })
            .collect())
    }

    pub async fn answer_join_requests(&self, jid: &str, people: &[String], let_in: bool) -> Result<()> {
        let client = self.client()?;
        let g = parse_jid(jid)?;
        let list: Vec<Jid> = people.iter().map(|p| parse_jid(p)).collect::<Result<_>>()?;
        let gr = client.groups();
        let res = if let_in { gr.approve_membership_requests(g, &list).await } else { gr.reject_membership_requests(g, &list).await }.map_err(|e| anyhow!("{e}"))?;
        if !res.is_empty() && res.iter().all(|r| !r.is_ok()) {
            bail!("WhatsApp didn't accept that (the request may have been withdrawn)");
        }
        Ok(())
    }

    /// Your own tag in a group ("Treasurer", "Dana's mum"). Empty removes it.
    pub async fn set_my_label(&self, core: &Core, jid: &str, label: &str) -> Result<()> {
        let client = self.client()?;
        client.groups().update_member_label(parse_jid(jid)?, label).await.map_err(|e| anyhow!("{e}"))?;
        if let Some(me) = self.me() {
            core.store.set_member_label(jid, &me, label)?;
        }
        Ok(())
    }

    pub async fn report_to_admins(&self, msg: &StoredMessage) -> Result<()> {
        let client = self.client()?;
        client.groups().report_messages_to_admins(parse_jid(&msg.chat_jid)?, std::slice::from_ref(&msg.id)).await.map_err(|e| anyhow!("{e}"))
    }

    pub async fn reported_messages(&self, core: &Core, jid: &str) -> Result<Vec<Reported>> {
        let client = self.client()?;
        let r = client.groups().get_reported_messages(parse_jid(jid)?).await.map_err(|e| anyhow!("{e}"))?;
        Ok(r.reports
            .into_iter()
            .map(|m| Reported { message_id: m.message_id, by: m.reporters.iter().map(|p| core.display_name(&core.canon(&p.jid.to_non_ad_string()))).collect() })
            .collect())
    }

    /// The group switches beyond the basic four: "link", "limit" and "reports".
    pub(crate) async fn group_setting_more(&self, jid: &str, setting: &str, on: bool) -> Result<()> {
        let client = self.client()?;
        let g = parse_jid(jid)?;
        let gr = client.groups();
        match setting {
            "link" => gr.set_member_link_mode(&g, if on { MemberLinkMode::AdminLink } else { MemberLinkMode::AllMemberLink }).await,
            "limit" => gr.set_limit_sharing(&g, on).await,
            "reports" => gr.set_allow_admin_reports(g, on).await,
            other => bail!("unknown group setting '{other}'"),
        }
        .map_err(|e| anyhow!("{e}"))
    }

    // ------------------------------------------------------------ channels you run

    pub async fn update_channel(&self, core: &Core, jid: &str, name: Option<&str>, description: Option<&str>) -> Result<()> {
        let client = self.client()?;
        client.newsletter().update(&parse_jid(jid)?, name, description).await.map_err(|e| anyhow!("{e}"))?;
        if let Some(n) = name {
            core.store.upsert_chat_meta(jid, Some(n), None, None, None, None)?;
        }
        core.emit(AppEvent::ChatsChanged);
        Ok(())
    }

    pub async fn set_channel_photo(&self, core: &Core, jid: &str, photo: Option<&Path>) -> Result<()> {
        let client = self.client()?;
        let j = parse_jid(jid)?;
        match photo {
            Some(p) => client.newsletter().set_picture(&j, &square_jpeg(p)?).await,
            None => client.newsletter().remove_picture(&j).await,
        }
        .map_err(|e| anyhow!("{e}"))?;
        self.forget_avatar(core, jid);
        Ok(())
    }

    /// Up to 200 followers (WhatsApp only shows admins their own channel's list).
    pub async fn channel_followers(&self, core: &Core, jid: &str) -> Result<Vec<Follower>> {
        let client = self.client()?;
        let list = client.newsletter().get_followers(&parse_jid(jid)?, 200).await.map_err(|e| anyhow!("{e}"))?;
        Ok(list
            .into_iter()
            .map(|f| {
                let jid = core.canon(&f.phone_jid.as_ref().unwrap_or(&f.jid).to_non_ad_string());
                let known = core.display_name(&jid);
                // no saved name: what they call themselves beats a bare number
                let bare = known.chars().all(|c| !c.is_alphabetic());
                let name = if bare { f.display_name.or(f.username.map(|u| format!("@{u}"))).unwrap_or(known) } else { known };
                Follower { jid, name, role: f.role.map(|r| format!("{r:?}").to_lowercase()).unwrap_or_else(|| "subscriber".into()) }
            })
            .collect())
    }

    pub async fn delete_channel(&self, core: &Core, jid: &str) -> Result<()> {
        let client = self.client()?;
        client.newsletter().delete(&parse_jid(jid)?).await.map_err(|e| anyhow!("{e}"))?;
        core.store.clear_chat(jid, true)?;
        core.emit(AppEvent::ChatsChanged);
        Ok(())
    }

    /// Edit (Some) or delete (None) one of your updates in a channel.
    pub(crate) async fn change_channel_post(&self, msg: &StoredMessage, text: Option<&str>) -> Result<()> {
        // Updates known only by the server's number can't be addressed.
        if msg.id.len() < 12 && msg.id.chars().all(|c| c.is_ascii_digit()) {
            bail!("this update can only be changed on your phone");
        }
        let client = self.client()?;
        let chat = parse_jid(&msg.chat_jid)?;
        let id = MessageId::new(&msg.id).map_err(|e| anyhow!("{e}"))?;
        let target = NewsletterMessageRef::new(&chat, Some(id), None).map_err(|e| anyhow!("{e}"))?;
        match text {
            Some(t) => client.newsletter().edit_message(&target, wa::Message::text(t)).await,
            None => client.newsletter().revoke_message(&target).await,
        }
        .map_err(|e| anyhow!("{e}"))
    }

    // ------------------------------------------------------------ you

    /// Your About, optionally with an emoji and an end time (seconds; 0 = until you change it).
    pub async fn set_about_for(&self, core: &Core, text: &str, emoji: &str, secs: u64) -> Result<()> {
        let client = self.client()?;
        let (text, emoji) = (text.trim(), emoji.trim());
        if text.is_empty() && emoji.is_empty() {
            client.profile().clear_text_status().await
        } else {
            let until = if secs == 0 { TextStatusExpiry::Never } else { TextStatusExpiry::After(std::time::Duration::from_secs(secs)) };
            client.profile().set_text_status(text, (!emoji.is_empty()).then_some(emoji), until).await
        }
        .map_err(|e| anyhow!("{e}"))?;
        if let Some(me) = self.me() {
            core.store.set_about(&me, format!("{emoji} {text}").trim())?;
        }
        Ok(())
    }

    /// Find who's behind "@name" (or "@name 1234" when the name is protected by a key).
    pub async fn find_username(&self, core: &Core, typed: &str) -> Result<Option<String>> {
        let Some((name, key)) = username_query(typed) else { bail!("type a username, like @name") };
        let client = self.client()?;
        match client.contacts().find_by_username(&name, key.as_deref()).await.map_err(|e| anyhow!("{e}"))? {
            UsernameLookup::Found(u) => {
                let jid = core.canon(&u.pn_jid.as_ref().unwrap_or(&u.jid).to_non_ad_string());
                // a name to show until we learn theirs
                if !core.display_name(&jid).chars().any(char::is_alphabetic) {
                    core.store.upsert_contact(&jid, None, Some(&format!("@{name}")))?;
                }
                Ok(Some(jid))
            }
            UsernameLookup::KeyRequired { .. } => bail!("{NEEDS_KEY}"),
            _ => Ok(None),
        }
    }

    // ------------------------------------------------------------ expired files

    /// WhatsApp's servers drop files after a few weeks. Ask your phone to upload this one
    /// again; returns the message with the file's new address.
    pub(crate) async fn ask_phone_for_file(&self, msg: &StoredMessage, original: &wa::Message) -> Result<wa::Message> {
        let client = self.client()?;
        let mut fresh = original.get_base_message().clone();
        let key: [u8; 32] = media_key(&fresh).and_then(|k| k.try_into().ok()).ok_or_else(|| anyhow!("this file has no key"))?;
        let chat = parse_jid(&msg.chat_jid)?;
        let sender: Option<Jid> = if !msg.from_me && msg.chat_jid.ends_with("@g.us") { msg.sender.parse().ok() } else { None };
        let id = MessageId::new(&msg.id).map_err(|e| anyhow!("{e}"))?;
        let target = MessageRef::new(&chat, id, sender.as_ref(), msg.from_me).map_err(|e| anyhow!("{e}"))?;
        match client.media_reupload().request(&MediaReuploadRequest { target, media_key: &key }).await {
            Ok(MediaRetryResult::Success { direct_path, .. }) => {
                set_media_path(&mut fresh, direct_path);
                Ok(fresh)
            }
            Ok(_) => bail!("{PHONE_LOST_FILE}"),
            Err(MediaReuploadError::Timeout { .. }) => bail!("{PHONE_SILENT}"),
            Err(e) => Err(anyhow!("{e}")),
        }
    }
}

/// "@name" or "@name 1234" → the bare name and its key.
pub fn username_query(typed: &str) -> Option<(String, Option<String>)> {
    let t = typed.trim().strip_prefix('@')?;
    let mut parts = t.split_whitespace();
    let name = parts.next()?.to_string();
    if name.len() < 3 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_') {
        return None;
    }
    let key = parts.next().map(str::to_string);
    if key.as_ref().is_some_and(|k| !k.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    Some((name, key))
}

fn media_key(m: &wa::Message) -> Option<Vec<u8>> {
    m.image_message
        .as_option()
        .and_then(|x| x.media_key.clone())
        .or_else(|| m.video_message.as_option().and_then(|x| x.media_key.clone()))
        .or_else(|| m.audio_message.as_option().and_then(|x| x.media_key.clone()))
        .or_else(|| m.sticker_message.as_option().and_then(|x| x.media_key.clone()))
        .or_else(|| m.document_message.as_option().and_then(|x| x.media_key.clone()))
        .map(|k| k.to_vec())
}

/// Point a message at the file's new address; the old full link is dead, so it goes.
fn set_media_path(m: &mut wa::Message, path: String) {
    if let Some(x) = m.image_message.as_option_mut() {
        (x.direct_path, x.url) = (Some(path), None);
    } else if let Some(x) = m.video_message.as_option_mut() {
        (x.direct_path, x.url) = (Some(path), None);
    } else if let Some(x) = m.audio_message.as_option_mut() {
        (x.direct_path, x.url) = (Some(path), None);
    } else if let Some(x) = m.sticker_message.as_option_mut() {
        (x.direct_path, x.url) = (Some(path), None);
    } else if let Some(x) = m.document_message.as_option_mut() {
        (x.direct_path, x.url) = (Some(path), None);
    }
}

// ---------------------------------------------------------------- calls made on the phone

/// A call from the phone's own log, as a row for the Calls tab. None for entries that aren't
/// a finished call (planned, still going) or don't say who it was with.
pub fn call_from_log(rec: &wa::CallLogRecord, id: &str, creator: &str, from_me: bool, is_me: impl Fn(&str) -> bool) -> Option<Call> {
    use wa::call_log_record::CallResult as R;
    if id.is_empty() || matches!(rec.call_result, Some(R::UPCOMING | R::INVALID | R::ONGOING)) {
        return None;
    }
    let group = rec.group_jid.clone().filter(|g| g.ends_with("@g.us"));
    let jid = match group {
        Some(g) => g,
        None if from_me => rec.participants.iter().filter_map(|p| p.user_jid.clone()).find(|j| !is_me(j))?,
        None => creator.to_string(),
    };
    if jid.is_empty() || (jid.ends_with("@g.us") && !from_me && creator.is_empty()) {
        return None;
    }
    let ts = rec.start_time.filter(|t| *t > 0)?;
    // seconds, but don't trust a value that could only be milliseconds
    let ts = if ts > 100_000_000_000 { ts / 1000 } else { ts };
    let secs = rec.duration.unwrap_or(0).max(0);
    let secs = if secs > 86_400 { secs / 1000 } else { secs };
    let missed = !from_me && matches!(rec.call_result, Some(R::MISSED | R::CANCELLED | R::UNAVAILABLE));
    Some(Call { id: id.to_string(), jid, name: String::new(), ts, missed, video: rec.is_video.unwrap_or(false), from_me, secs })
}

/// Keep a call the phone told us about (it fills the Calls tab; no notification, no chat line).
pub fn log_phone_call(core: &Core, rec: &wa::CallLogRecord, id: &str, creator: &str, from_me: bool) {
    let mine: Vec<String> = core.wa.my_ids();
    let bare = |j: &str| j.parse::<Jid>().map(|j| j.to_non_ad_string()).unwrap_or_else(|_| j.to_string());
    let Some(mut call) = call_from_log(rec, id, creator, from_me, |j| mine.contains(&bare(j))) else { return };
    call.jid = core.canon(&bare(&call.jid));
    if let Err(e) = core.store.sync_call(&call) {
        log::warn!("phone call log: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wa::call_log_record::{CallResult, ParticipantInfo};

    fn rec(result: CallResult, people: &[&str]) -> wa::CallLogRecord {
        let mut r = wa::CallLogRecord::default();
        r.call_result = Some(result);
        r.start_time = Some(1_760_000_000);
        r.duration = Some(91);
        r.participants = people
            .iter()
            .map(|p| {
                let mut i = ParticipantInfo::default();
                i.user_jid = Some(p.to_string());
                i
            })
            .collect();
        r
    }

    #[test]
    fn phone_calls_become_rows() {
        let me = |j: &str| j == "1@s.whatsapp.net";
        // I called: the other person is among the participants, not the creator
        let c = call_from_log(&rec(CallResult::CONNECTED, &["1@s.whatsapp.net", "2@s.whatsapp.net"]), "A", "1@s.whatsapp.net", true, me).unwrap();
        assert_eq!((c.jid.as_str(), c.from_me, c.missed, c.secs, c.ts), ("2@s.whatsapp.net", true, false, 91, 1_760_000_000));
        // they called and gave up: missed
        let c = call_from_log(&rec(CallResult::CANCELLED, &["1@s.whatsapp.net"]), "B", "3@s.whatsapp.net", false, me).unwrap();
        assert_eq!((c.jid.as_str(), c.missed), ("3@s.whatsapp.net", true));
        // I gave up calling: not a missed call
        assert!(!call_from_log(&rec(CallResult::CANCELLED, &["2@s.whatsapp.net"]), "C", "1@s.whatsapp.net", true, me).unwrap().missed);
        // a group call belongs to the group
        let mut g = rec(CallResult::MISSED, &[]);
        g.group_jid = Some("9@g.us".into());
        assert_eq!(call_from_log(&g, "D", "3@s.whatsapp.net", false, me).unwrap().jid, "9@g.us");
        // planned calls and calls with nobody named aren't rows
        assert!(call_from_log(&rec(CallResult::UPCOMING, &["2@s.whatsapp.net"]), "E", "1@s.whatsapp.net", true, me).is_none());
        assert!(call_from_log(&rec(CallResult::CONNECTED, &[]), "F", "1@s.whatsapp.net", true, me).is_none());
    }

    #[test]
    fn usernames() {
        assert_eq!(username_query("@dana.k"), Some(("dana.k".into(), None)));
        assert_eq!(username_query(" @dana 1234 "), Some(("dana".into(), Some("1234".into()))));
        assert_eq!(username_query("dana"), None);
        assert_eq!(username_query("@d"), None);
        assert_eq!(username_query("@dana key"), None);
        assert_eq!(username_query("@דנה"), None);
    }

    #[test]
    fn expired_file_gets_a_new_address() {
        let mut m = wa::Message::default();
        let mut i = wa::message::ImageMessage::default();
        i.url = Some("https://old".into());
        i.direct_path = Some("/old".into());
        i.media_key = Some(vec![7u8; 32].into());
        m.image_message = whatsapp_rust::waproto::protobuf::MessageField::some(i);
        assert_eq!(media_key(&m).unwrap(), vec![7u8; 32]);
        set_media_path(&mut m, "/new".into());
        let i = m.image_message.as_option().unwrap();
        assert_eq!((i.direct_path.as_deref(), i.url.as_deref()), (Some("/new"), None));
    }
}
