//! The rest of WhatsApp beyond chatting: profile photos, "about" texts,
//! presence, group administration, new chats and groups, polls, status
//! updates, channels, communities, privacy, blocking and reports.

use std::path::PathBuf;

use anyhow::{Result, anyhow, bail};
use serde::Serialize;
use whatsapp_rust::prelude::*;

use crate::core::{AppEvent, Core};
use crate::store::Message as StoredMessage;
use crate::wa::{WaHandle, decode_raw, parse_jid};

#[derive(Debug, Clone, Default, Serialize)]
pub struct Participant {
    pub jid: String,
    pub name: String,
    /// 0 member, 1 admin, 2 owner.
    pub admin: u8,
    /// Their tag in this group, if they set one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct GroupInfo {
    pub jid: String,
    pub subject: String,
    pub description: String,
    pub creator: String,
    pub created: i64,
    pub participants: Vec<Participant>,
    pub announce: bool,
    pub locked: bool,
    pub approval: bool,
    pub ephemeral: u32,
    pub i_am_admin: bool,
    pub is_community: bool,
    /// Members (not only admins) may add people.
    pub members_can_add: bool,
    /// Only admins may share the invite link.
    pub link_admins_only: bool,
    /// Advanced chat privacy: people can't export the chat or save its media automatically.
    pub limit_sharing: bool,
    /// Members can report messages to the admins.
    pub admin_reports: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Channel {
    pub jid: String,
    pub name: String,
    pub description: String,
    pub followers: u64,
    pub verified: bool,
    pub muted: bool,
    /// Picture's CDN path (plain, not encrypted).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub picture: String,
    /// Invite code: https://whatsapp.com/channel/<code>
    #[serde(skip_serializing_if = "String::is_empty")]
    pub invite: String,
    pub created: i64,
    /// owner, admin, subscriber or guest.
    pub role: String,
}

impl Channel {
    pub fn link(&self) -> Option<String> {
        (!self.invite.is_empty()).then(|| format!("https://whatsapp.com/channel/{}", self.invite))
    }
    pub fn is_admin(&self) -> bool {
        self.role == "owner" || self.role == "admin"
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ChannelPost {
    pub id: u64,
    pub ts: i64,
    pub text: String,
    pub reactions: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Community {
    pub jid: String,
    pub name: String,
    /// Groups in the community (not the announcements group): JID and name.
    pub groups: Vec<(String, String)>,
    /// Member counts, in the same order as `groups` (0 = unknown).
    pub sizes: Vec<u32>,
    /// The announcements group everyone in the community is in.
    pub announcements: String,
    pub members: u32,
    /// Whether I'm in each of `groups`, in the same order.
    pub joined: Vec<bool>,
}

impl Community {
    pub fn is_joined(&self, i: usize) -> bool {
        self.joined.get(i).copied().unwrap_or(false)
    }
}

/// Privacy categories shown in Settings, with the values each accepts.
pub const PRIVACY: &[(&str, &str, &[&str])] = &[
    ("last", "Last seen", &["all", "contacts", "contact_blacklist", "none"]),
    ("online", "Online", &["all", "match_last_seen"]),
    ("profile", "Profile photo", &["all", "contacts", "contact_blacklist", "none"]),
    ("status", "About", &["all", "contacts", "contact_blacklist", "none"]),
    ("groupadd", "Groups", &["all", "contacts", "contact_blacklist"]),
    ("readreceipts", "Read receipts", &["all", "none"]),
    ("calladd", "Calls", &["all", "known"]),
];

fn privacy_category(s: &str) -> whatsapp_rust::wacore::iq::privacy::PrivacyCategory {
    use whatsapp_rust::wacore::iq::privacy::PrivacyCategory as C;
    match s {
        "last" => C::Last,
        "online" => C::Online,
        "profile" => C::Profile,
        "status" => C::Status,
        "groupadd" => C::GroupAdd,
        "readreceipts" => C::ReadReceipts,
        "calladd" => C::CallAdd,
        other => C::Other(other.to_string()),
    }
}

fn privacy_value(s: &str) -> whatsapp_rust::wacore::iq::privacy::PrivacyValue {
    use whatsapp_rust::wacore::iq::privacy::PrivacyValue as V;
    match s {
        "all" => V::All,
        "contacts" => V::Contacts,
        "none" => V::None,
        "contact_blacklist" => V::ContactBlacklist,
        "match_last_seen" => V::MatchLastSeen,
        "known" => V::Known,
        _ => V::All,
    }
}

pub(crate) fn channel_from(n: whatsapp_rust::features::NewsletterMetadata) -> Channel {
    let v = format!("{:?}", n.verification).to_lowercase();
    Channel {
        jid: n.jid.to_string(),
        name: n.name,
        description: n.description.unwrap_or_default(),
        followers: n.subscriber_count,
        verified: v.contains("verified") && !v.contains("unverified"),
        muted: n.muted.unwrap_or(false),
        picture: n.preview_url.or(n.picture_url).unwrap_or_default(),
        invite: n.invite_code.unwrap_or_default(),
        created: n.creation_time.unwrap_or(0) as i64,
        role: n.role.map(|r| format!("{r:?}").to_lowercase()).unwrap_or_else(|| "subscriber".into()),
    }
}

fn safe_name(jid: &str) -> String {
    jid.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect()
}

/// sha256 of an option name: how poll votes refer to options.
fn option_hash(name: &str) -> Vec<u8> {
    use sha2::Digest;
    sha2::Sha256::digest(name.as_bytes()).to_vec()
}

impl WaHandle {
    /// A contact's or group's profile photo, cached on disk for a day.
    /// `None` when there is none or we may not see it.
    pub async fn avatar(&self, core: &Core, jid: &str) -> Option<PathBuf> {
        let dir = core.data_dir.join("avatars");
        let file = dir.join(format!("{}.jpg", safe_name(jid)));
        let none = dir.join(format!("{}.none", safe_name(jid)));
        let fresh = |p: &PathBuf| {
            std::fs::metadata(p)
                .and_then(|m| m.modified())
                .map(|t| t.elapsed().unwrap_or_default().as_secs() < 24 * 3600)
                .unwrap_or(false)
        };
        if file.exists() && fresh(&file) {
            return Some(file);
        }
        if none.exists() && fresh(&none) {
            return None;
        }
        let _ = std::fs::create_dir_all(&dir);
        let client = self.client().ok()?;
        let j = parse_jid(jid).ok()?;
        if jid.ends_with("@newsletter") {
            // Channel pictures are plain files on WhatsApp's CDN.
            let meta = client.newsletter().get_metadata(&j).await.ok()?;
            let Some(path) = meta.preview_url.or(meta.picture_url) else {
                let _ = std::fs::write(&none, b"");
                return None;
            };
            let url = if path.starts_with("http") { path } else { format!("https://mmg.whatsapp.net{path}") };
            let bytes = tokio::task::spawn_blocking(move || -> Option<Vec<u8>> {
                let mut resp = ureq::get(&url).call().ok()?;
                resp.body_mut().with_config().limit(5 * 1024 * 1024).read_to_vec().ok()
            })
            .await
            .ok()
            .flatten()?;
            std::fs::write(&file, bytes).ok()?;
            let _ = std::fs::remove_file(&none);
            return Some(file);
        }
        use whatsapp_rust::{ProfilePictureRequest, ProfilePictureTarget, ProfilePictureType};
        let target = if jid.ends_with("@g.us") { ProfilePictureTarget::Group(&j) } else { ProfilePictureTarget::Contact(&j) };
        let found = client.pictures().lookup(ProfilePictureRequest::new(target, ProfilePictureType::Preview)).await.ok()?.into_found();
        let Some(pic) = found else {
            let _ = std::fs::write(&none, b"");
            return file.exists().then_some(file);
        };
        let url = pic.url.clone();
        let bytes = tokio::task::spawn_blocking(move || -> Option<Vec<u8>> {
            let mut resp = ureq::get(&url).call().ok()?;
            resp.body_mut().with_config().limit(5 * 1024 * 1024).read_to_vec().ok()
        })
        .await
        .ok()
        .flatten()?;
        std::fs::write(&file, bytes).ok()?;
        let _ = std::fs::remove_file(&none);
        Some(file)
    }

    pub fn forget_avatar(&self, core: &Core, jid: &str) {
        let dir = core.data_dir.join("avatars");
        let _ = std::fs::remove_file(dir.join(format!("{}.jpg", safe_name(jid))));
        let _ = std::fs::remove_file(dir.join(format!("{}.none", safe_name(jid))));
    }

    /// A person's "about" text (cached for 6 hours).
    pub async fn about(&self, core: &Core, jid: &str) -> Option<String> {
        if let Some((about, ts)) = core.store.about(jid) {
            if chrono::Utc::now().timestamp() - ts < 6 * 3600 {
                return Some(about);
            }
        }
        let client = self.client().ok()?;
        let j = parse_jid(jid).ok()?;
        let info = client.contacts().get_user_info(std::slice::from_ref(&j)).await.ok()?;
        let about = info.into_values().next().and_then(|u| u.status).unwrap_or_default();
        let _ = core.store.set_about(jid, &about);
        Some(about)
    }

    /// Ask to be told when this person is online / last seen.
    pub async fn watch_presence(&self, jid: &str) -> Result<()> {
        let client = self.client()?;
        self.keeping.lock().unwrap().insert(jid.to_string());
        client.presence().subscribe(parse_jid(jid)?).await.map_err(|e| anyhow!("{e}"))
    }

    pub fn keeps_presence(&self, jid: &str) -> bool {
        self.keeping.lock().unwrap().contains(jid)
    }

    /// Follow who is online among these people until `stop`: it starts once the group has
    /// been open for a moment, asks for about three people a second, and stops following
    /// them at the end (except people whose own chat is open).
    pub async fn follow_presence(&self, people: &[String], stop: &tokio::sync::Notify) {
        let wait = |ms: u64| async move {
            tokio::select! {
                _ = tokio::time::sleep(std::time::Duration::from_millis(ms)) => false,
                _ = stop.notified() => true,
            }
        };
        if wait(1500).await {
            return;
        }
        let mut mine: Vec<&String> = Vec::new();
        let mut stopped = false;
        for p in people {
            let (Ok(client), Ok(j)) = (self.client(), parse_jid(p)) else { break };
            let first = {
                let mut f = self.following.lock().unwrap();
                let n = f.entry(p.clone()).or_insert(0);
                *n += 1;
                *n == 1
            };
            mine.push(p);
            if first && !self.keeps_presence(p) {
                if let Err(e) = client.presence().subscribe(j).await {
                    log::debug!("following who's online: {e}");
                }
                stopped = wait(350).await;
                if stopped {
                    break;
                }
            }
        }
        if !stopped {
            stop.notified().await;
        }
        for p in mine {
            let last = {
                let mut f = self.following.lock().unwrap();
                let left = f.get(p).copied().unwrap_or(1) - 1;
                if left == 0 {
                    f.remove(p);
                } else {
                    f.insert(p.clone(), left);
                }
                left == 0
            };
            if last && !self.keeps_presence(p) {
                if let (Ok(client), Ok(j)) = (self.client(), parse_jid(p)) {
                    let _ = client.presence().unsubscribe(&j).await;
                }
            }
        }
    }

    /// Show (or stop showing) "typing…" to the other side.
    pub async fn typing(&self, jid: &str, on: bool) -> Result<()> {
        let client = self.client()?;
        let j = parse_jid(jid)?;
        let cs = client.chatstate();
        if on { cs.send_composing(&j).await } else { cs.send_paused(&j).await }.map_err(|e| anyhow!("{e}"))
    }

    pub async fn group_info(&self, core: &Core, jid: &str) -> Result<GroupInfo> {
        use whatsapp_rust::wacore::iq::groups::ParticipantType;
        let client = self.client()?;
        let meta = client.groups().fetch_metadata(&parse_jid(jid)?).await.map_err(|e| anyhow!("{e}"))?;
        let me_pn = client.pn().map(|j| j.to_non_ad_string()).unwrap_or_default();
        let me_lid = client.lid().map(|j| j.to_non_ad_string()).unwrap_or_default();
        let mut i_am_admin = false;
        // who is who, so that mentions and receipts find their names
        core.learn_lids(meta.participants.iter().filter_map(|p| Some((p.jid.to_non_ad_string(), p.phone_number.as_ref()?.to_non_ad_string()))));
        let labels = core.store.member_labels(jid);
        let mut participants: Vec<Participant> = meta
            .participants
            .iter()
            .map(|p| {
                let jid = core.canon(&p.phone_number.as_ref().unwrap_or(&p.jid).to_non_ad_string());
                let raw = p.jid.to_non_ad_string();
                let admin = match p.participant_type {
                    ParticipantType::SuperAdmin => 2,
                    ParticipantType::Admin => 1,
                    _ => 0,
                };
                let me = jid == me_pn || raw == me_lid || raw == me_pn;
                if me && admin > 0 {
                    i_am_admin = true;
                }
                let name = if me { "You".to_string() } else { core.person(&jid).short() };
                let label = labels.get(&jid).cloned().unwrap_or_default();
                Participant { jid, name, admin, label }
            })
            .collect();
        participants.sort_by(|a, b| (a.name != "You").cmp(&(b.name != "You")).then(b.admin.cmp(&a.admin)).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        if let Some(s) = meta.subject.as_deref() {
            let _ = core.store.upsert_chat_meta(jid, Some(s), None, None, None, None);
        }
        let _ = core.store.set_members(jid, participants.len() as i64);
        let ephemeral = meta.ephemeral.as_ref().and_then(|e| e.expiration).unwrap_or(0);
        let _ = core.store.set_chat_flag(jid, "ephemeral", ephemeral as i64);
        Ok(GroupInfo {
            jid: jid.to_string(),
            subject: meta.subject.clone().unwrap_or_default(),
            description: meta.description.clone().unwrap_or_default(),
            creator: meta.creator_pn.as_ref().or(meta.creator.as_ref()).map(|j| core.display_name(&core.canon(&j.to_non_ad_string()))).unwrap_or_default(),
            created: meta.creation_time.unwrap_or(0) as i64,
            participants,
            announce: meta.is_announcement,
            locked: meta.is_locked,
            approval: meta.membership_approval,
            ephemeral,
            i_am_admin,
            is_community: meta.is_parent_group,
            members_can_add: matches!(meta.member_add_mode, Some(whatsapp_rust::wacore::iq::groups::MemberAddMode::AllMemberAdd)),
            link_admins_only: !matches!(meta.member_link_mode, Some(whatsapp_rust::MemberLinkMode::AllMemberLink)),
            limit_sharing: meta.is_limit_sharing_enabled,
            admin_reports: meta.allow_admin_reports,
        })
    }

    pub async fn group_set_subject(&self, core: &Core, jid: &str, subject: &str) -> Result<()> {
        use whatsapp_rust::wacore::iq::groups::GroupSubject;
        let client = self.client()?;
        let s = GroupSubject::new(subject).map_err(|e| anyhow!("{e}"))?;
        client.groups().set_subject(parse_jid(jid)?, s).await.map_err(|e| anyhow!("{e}"))?;
        core.store.upsert_chat_meta(jid, Some(subject), None, None, None, None)?;
        core.emit(AppEvent::ChatsChanged);
        Ok(())
    }

    pub async fn group_set_description(&self, jid: &str, text: &str) -> Result<()> {
        use whatsapp_rust::wacore::iq::groups::GroupDescription;
        let client = self.client()?;
        let d = if text.trim().is_empty() { None } else { Some(GroupDescription::new(text).map_err(|e| anyhow!("{e}"))?) };
        client
            .groups()
            .set_description(parse_jid(jid)?, d, whatsapp_rust::PreviousDescription::Resolve)
            .await
            .map_err(|e| anyhow!("{e}"))
    }

    /// op: "add" | "remove" | "promote" | "demote"
    pub async fn group_members(&self, jid: &str, op: &str, members: &[String]) -> Result<()> {
        let client = self.client()?;
        let g = parse_jid(jid)?;
        let list: Vec<Jid> = members.iter().map(|m| parse_jid(m)).collect::<Result<_>>()?;
        let gr = client.groups();
        let res = match op {
            "add" => gr.add_participants(g, &list).await,
            "remove" => gr.remove_participants(g, &list).await,
            "promote" => gr.promote_participants(g, &list).await,
            _ => gr.demote_participants(g, &list).await,
        };
        res.map(|_| ()).map_err(|e| anyhow!("{e}"))
    }

    pub async fn group_invite_link(&self, jid: &str, reset: bool) -> Result<String> {
        let client = self.client()?;
        let code = client.groups().get_invite_link(parse_jid(jid)?, reset).await.map_err(|e| anyhow!("{e}"))?;
        Ok(if code.starts_with("http") { code } else { format!("https://chat.whatsapp.com/{code}") })
    }

    /// setting: "announce" | "locked" | "add" | "approval" | "link" | "limit" | "reports"
    pub async fn group_setting(&self, jid: &str, setting: &str, on: bool) -> Result<()> {
        if matches!(setting, "link" | "limit" | "reports") {
            return self.group_setting_more(jid, setting, on).await;
        }
        let client = self.client()?;
        let g = parse_jid(jid)?;
        let gr = client.groups();
        match setting {
            "announce" => gr.set_announce(g, on).await,
            "locked" => gr.set_locked(g, on).await,
            "add" => {
                use whatsapp_rust::wacore::iq::groups::MemberAddMode as A;
                gr.set_member_add_mode(&g, if on { A::AdminAdd } else { A::AllMemberAdd }).await
            }
            _ => {
                use whatsapp_rust::wacore::iq::groups::MembershipApprovalMode as M;
                gr.set_membership_approval(g, if on { M::On } else { M::Off }).await
            }
        }
        .map_err(|e| anyhow!("{e}"))
    }

    /// Disappearing messages: seconds (0 = off). Works for groups and 1:1 chats.
    pub async fn set_disappearing(&self, core: &Core, jid: &str, seconds: u32) -> Result<()> {
        let client = self.client()?;
        if jid.ends_with("@g.us") {
            client.groups().set_ephemeral(parse_jid(jid)?, seconds).await.map_err(|e| anyhow!("{e}"))?;
        } else {
            use whatsapp_rust::waproto::whatsapp::message::protocol_message::Type;
            let mut p = wa::message::ProtocolMessage::default();
            p.r#type = Some(Type::EPHEMERAL_SETTING);
            p.ephemeral_expiration = Some(seconds);
            let mut m = wa::Message::default();
            m.protocol_message = MessageField::some(p);
            client.send_message(parse_jid(jid)?, m).await.map_err(|e| anyhow!("{e}"))?;
        }
        core.store.set_chat_flag(jid, "ephemeral", seconds as i64)?;
        core.emit(AppEvent::ChatsChanged);
        Ok(())
    }

    pub async fn create_group(&self, core: &Core, subject: &str, members: &[String]) -> Result<String> {
        use whatsapp_rust::wacore::iq::groups::{GroupCreateOptions, GroupParticipantOptions};
        let client = self.client()?;
        let participants = members.iter().map(|m| parse_jid(m).map(GroupParticipantOptions::new)).collect::<Result<Vec<_>>>()?;
        let opts = GroupCreateOptions::builder().subject(subject).participants(participants).build();
        let res = client.groups().create_group(opts).await.map_err(|e| anyhow!("{e}"))?;
        let jid = res.metadata.id.to_non_ad_string();
        let now = chrono::Utc::now().timestamp();
        core.store.upsert_chat_meta(&jid, Some(subject), Some(now), Some(0), None, None)?;
        core.store.insert_system(&jid, &format!("created-{now}"), now, "You created this group")?;
        core.emit(AppEvent::ChatsChanged);
        Ok(jid)
    }

    /// Turn a typed phone number into a WhatsApp chat, if the number uses WhatsApp.
    pub async fn check_number(&self, number: &str) -> Result<Option<String>> {
        let digits: String = number.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() < 7 {
            return Err(anyhow!("enter the full number with country code"));
        }
        let client = self.client()?;
        let j: Jid = format!("{digits}@s.whatsapp.net").parse().map_err(|e| anyhow!("{e}"))?;
        let res = client.contacts().is_on_whatsapp(&[j]).await.map_err(|e| anyhow!("{e}"))?;
        Ok(res.into_iter().find(|r| r.is_registered).map(|r| r.pn_jid.unwrap_or(r.jid).to_non_ad_string()))
    }

    pub async fn send_poll(&self, core: &Core, jid: &str, question: &str, options: &[String], multi: bool) -> Result<String> {
        let client = self.client()?;
        if jid.ends_with("@newsletter") {
            // a channel you run: channel polls are built differently (no vote secret)
            let sent = client.newsletter().send_poll(&parse_jid(jid)?, question, options, if multi { 0 } else { 1 }).await.map_err(|e| anyhow!("{e}"))?;
            return Ok(sent.message_id.to_string());
        }
        let created = client
            .polls()
            .create(parse_jid(jid)?, question, options, if multi { 0 } else { 1 })
            .await
            .map_err(|e| anyhow!("{e}"))?;
        let id = created.send_result().message_id.to_string();
        let mut poll = wa::message::PollCreationMessage::default();
        poll.name = Some(question.to_string());
        poll.selectable_options_count = Some(if multi { 0 } else { 1 });
        poll.options = options
            .iter()
            .map(|o| {
                let mut opt = wa::message::poll_creation_message::Option::default();
                opt.option_name = Some(o.clone());
                opt
            })
            .collect();
        let mut msg = wa::Message::default();
        msg.poll_creation_message_v3 = MessageField::some(poll);
        let mut ctx = wa::MessageContextInfo::default();
        ctx.message_secret = Some(created.secret().as_bytes().to_vec());
        msg.message_context_info = MessageField::some(ctx);
        let me = client.pn().map(|j| j.to_non_ad_string()).unwrap_or_default();
        crate::wa::store_own(core, jid, &id, &me, &msg);
        Ok(id)
    }

    /// Vote on a poll (replacing any earlier vote). Empty `options` removes the vote.
    pub async fn vote(&self, core: &Core, poll: &StoredMessage, options: &[String]) -> Result<()> {
        let client = self.client()?;
        let raw = decode_raw(poll).ok_or_else(|| anyhow!("this poll arrived before Kestrel kept originals"))?;
        let secret = raw
            .message_context_info
            .as_option()
            .and_then(|c| c.message_secret.clone())
            .ok_or_else(|| anyhow!("this poll can't be voted on from here"))?;
        let creator: Jid = if poll.from_me {
            client.pn().map(|j| j.to_non_ad()).ok_or_else(|| anyhow!("own number unknown"))?
        } else if poll.chat_jid.ends_with("@g.us") {
            parse_jid(&poll.sender)?
        } else {
            parse_jid(&poll.chat_jid)?
        };
        client
            .polls()
            .vote_raw(parse_jid(&poll.chat_jid)?, &poll.id, &creator, &secret, options)
            .await
            .map_err(|e| anyhow!("{e}"))?;
        core.store.set_vote(&poll.chat_jid, &poll.id, "me", options)?;
        core.emit(AppEvent::ChatsChanged);
        Ok(())
    }

    /// Decrypt an incoming vote and store it.
    pub(crate) async fn record_vote(&self, core: &Core, chat: &str, voter: &str, update: &wa::message::PollUpdateMessage) {
        let Ok(client) = self.client() else { return };
        let Some(key) = update.poll_creation_message_key.as_option() else { return };
        let Some(poll_id) = key.id.clone() else { return };
        let Ok(Some(poll)) = core.store.find_message(chat, &poll_id) else { return };
        let Some(raw) = decode_raw(&poll) else { return };
        let Some(secret) = raw.message_context_info.as_option().and_then(|c| c.message_secret.clone()) else { return };
        let Some(vote) = update.vote.as_option() else { return };
        let (Some(payload), Some(iv)) = (vote.enc_payload.as_deref(), vote.enc_iv.as_deref()) else { return };
        let creator: Jid = if poll.from_me {
            match client.pn() {
                Some(j) => j.to_non_ad(),
                None => return,
            }
        } else if chat.ends_with("@g.us") {
            match poll.sender.parse() {
                Ok(j) => j,
                Err(_) => return,
            }
        } else {
            match chat.parse() {
                Ok(j) => j,
                Err(_) => return,
            }
        };
        let voter_jid: Jid = match voter.parse() {
            Ok(j) => j,
            Err(_) => return,
        };
        let ct = whatsapp_rust::wacore::poll::PollVoteCiphertext { enc_payload: payload, enc_iv: iv };
        let hashes = match client.polls().decrypt_vote_raw(ct, &secret, &poll_id, &creator, &voter_jid).await {
            Ok(h) => h,
            Err(e) => return log::debug!("poll vote: {e}"),
        };
        let names: Vec<String> = poll_options(&raw).into_iter().filter(|o| hashes.contains(&option_hash(o))).collect();
        let who = if voter_jid.to_non_ad_string() == client.pn().map(|j| j.to_non_ad_string()).unwrap_or_default() { "me".to_string() } else { voter.to_string() };
        let _ = core.store.set_vote(chat, &poll_id, &who, &names);
        if who != "me" {
            core.emit(AppEvent::Vote { chat: chat.to_string(), poll: poll_id, voter: core.canon(voter), options: names });
        }
        core.emit(AppEvent::ChatsChanged);
    }

    /// The status privacy set on the phone, as (mode, people listed):
    /// 0 only share with, 1 my contacts except, 2 my contacts, 3 close friends,
    /// 4 a custom list. None until it has synced.
    pub fn status_privacy(&self) -> Option<(i32, Vec<String>)> {
        let a = self.client().ok()?.status().audience()?;
        let mode = a.mode.as_ref().or(a.modes.first()).map(|m| m.to_i32()).unwrap_or(2);
        let mut people = a.user_jid.clone();
        if mode == 4 {
            for l in a.custom_lists.iter().filter(|l| l.is_selected.unwrap_or(false)) {
                people.extend(l.user_jid.iter().cloned());
            }
        }
        Some((mode, people))
    }

    /// Change who sees my status: 0 only share with…, 1 my contacts except…,
    /// 2 my contacts. It starts from the setting the phone synced, so its other
    /// parts (close-friends and custom lists, sharing to other apps) stay as
    /// they are, and refuses when that setting hasn't synced or isn't a plain one.
    pub async fn set_status_privacy(&self, core: &Core, mode: i32, people: &[String]) -> Result<()> {
        let client = self.client()?;
        let Some(cur) = client.status().audience() else {
            bail!("your phone's status privacy hasn't reached Kestrel yet: open Status privacy on the phone once, then try again");
        };
        let cur_mode = cur.mode.as_ref().or(cur.modes.first()).map(|m| m.to_i32()).unwrap_or(2);
        if matches!(cur_mode, 3 | 4) || cur.modes.len() > 1 {
            bail!("your status goes to close friends or a custom list: change it on your phone");
        }
        if !(0..=2).contains(&mode) {
            bail!("unknown status privacy");
        }
        if mode == 0 && people.is_empty() {
            bail!("pick at least one person to share with");
        }
        // the same kind of ids the phone uses in its list
        let lids = cur.user_jid.iter().any(|j| j.ends_with("@lid"));
        let ids: Vec<String> = people.iter().map(|j| if lids { core.lid_for(j).unwrap_or_else(|| j.clone()) } else { core.canon(j) }).collect();
        let mut a = (*cur).clone();
        a.mode = Some(mode.into());
        if !a.modes.is_empty() {
            a.modes = vec![mode.into()];
        }
        a.user_jid = if mode == 2 { Vec::new() } else { ids };
        let mut value = wa::SyncActionValue::default();
        value.status_privacy = MessageField::some(a);
        value.timestamp = Some(chrono::Utc::now().timestamp_millis());
        client.send_app_state_action(&whatsapp_rust::schemas::STATUS_PRIVACY, &[], &value).await.map_err(|e| anyhow!("{e}"))?;
        Ok(())
    }

    /// Who a status update goes to, following the status privacy set on the
    /// phone (my contacts / my contacts except… / only share with…); saved
    /// contacts until that has synced. Always includes me, for my other devices.
    pub(crate) fn status_audience(&self, core: &Core) -> Result<(Vec<Jid>, whatsapp_rust::features::StatusSendOptions)> {
        use whatsapp_rust::features::{StatusPrivacySetting as P, StatusSendOptions};
        let client = self.client()?;
        let contacts = core.store.saved_contact_jids()?;
        let (jids, privacy): (Vec<String>, P) = match self.status_privacy() {
            // only share with… (close friends and custom lists are allow lists too)
            Some((0 | 3 | 4, people)) => (people, P::AllowList),
            Some((1, people)) => {
                let except: std::collections::HashSet<String> = people.iter().map(|j| core.canon(j)).collect();
                (contacts.into_iter().filter(|j| !except.contains(&core.canon(j))).collect(), P::DenyList)
            }
            _ => (contacts, P::Contacts),
        };
        let mut audience: Vec<Jid> = jids.iter().filter_map(|j| j.parse().ok()).collect();
        if let Some(me) = client.pn() {
            audience.push(me.to_non_ad());
        }
        Ok((audience, StatusSendOptions::default().with_privacy(privacy)))
    }

    /// Post a text status update, to the people the status privacy allows.
    pub async fn post_status(&self, core: &Core, text: &str, argb: u32) -> Result<()> {
        let client = self.client()?;
        let (audience, opts) = self.status_audience(core)?;
        let font = wa::message::extended_text_message::FontType::SYSTEM;
        let res = client
            .status()
            .send_text(text, argb, font, &audience, opts)
            .await
            .map_err(|e| anyhow!("{e}"))?;
        let id = res.message_id.to_string();
        let mut ext = wa::message::ExtendedTextMessage::default();
        ext.text = Some(text.to_string());
        ext.background_argb = Some(argb);
        let mut msg = wa::Message::default();
        msg.extended_text_message = MessageField::some(ext);
        let me = client.pn().map(|j| j.to_non_ad_string()).unwrap_or_default();
        crate::wa::store_own(core, "status@broadcast", &id, &me, &msg);
        Ok(())
    }

    pub async fn channels(&self) -> Result<Vec<Channel>> {
        let client = self.client()?;
        let list = client.newsletter().list_subscribed().await.map_err(|e| anyhow!("{e}"))?;
        Ok(list.into_iter().map(channel_from).collect())
    }

    /// One channel's details (followers, picture, link), by JID.
    pub async fn channel_meta(&self, jid: &str) -> Result<Channel> {
        let client = self.client()?;
        let n = client.newsletter().get_metadata(&parse_jid(jid)?).await.map_err(|e| anyhow!("{e}"))?;
        Ok(channel_from(n))
    }

    pub async fn channel_posts(&self, jid: &str) -> Result<Vec<ChannelPost>> {
        let client = self.client()?;
        let posts = client.newsletter().get_messages(parse_jid(jid)?, 40, None).await.map_err(|e| anyhow!("{e}"))?;
        let mut out: Vec<ChannelPost> = posts
            .into_iter()
            .map(|p| ChannelPost {
                id: p.server_id,
                ts: p.timestamp as i64,
                text: p.message.as_ref().and_then(crate::wa::extract).map(|x| x.text).unwrap_or_else(|| "—".into()),
                reactions: p.reactions.iter().map(|r| format!("{} {}", r.code, r.count)).collect::<Vec<_>>().join("  "),
            })
            .collect();
        out.sort_by_key(|p| p.ts);
        Ok(out)
    }

    pub async fn leave_channel(&self, jid: &str) -> Result<()> {
        let client = self.client()?;
        client.newsletter().leave(&parse_jid(jid)?).await.map_err(|e| anyhow!("{e}"))
    }

    pub async fn communities(&self) -> Result<Vec<Community>> {
        let client = self.client()?;
        let list = client.community().list_participating().await.map_err(|e| anyhow!("{e}"))?;
        // the groups I'm in, in one request, to tell joined subgroups from the rest
        let mine: std::collections::HashSet<String> = client.groups().list_participating().await.map(|v| v.into_iter().map(|g| g.id.to_non_ad_string()).collect()).unwrap_or_default();
        let mut out = Vec::new();
        for c in list {
            let subs = client.community().get_subgroups(&c.id).await.unwrap_or_default();
            let announcements = subs.iter().find(|g| g.is_default_sub_group).map(|g| g.id.to_non_ad_string()).unwrap_or_default();
            let others: Vec<_> = subs.iter().filter(|g| !g.is_default_sub_group).collect();
            out.push(Community {
                jid: c.id.to_non_ad_string(),
                name: c.subject.unwrap_or_default(),
                groups: others.iter().map(|g| (g.id.to_non_ad_string(), g.subject.clone())).collect(),
                sizes: others.iter().map(|g| g.participant_count.unwrap_or(0)).collect(),
                announcements,
                members: c.participant_count.unwrap_or(0),
                joined: others.iter().map(|g| mine.contains(&g.id.to_non_ad_string())).collect(),
            });
        }
        Ok(out)
    }

    /// Exit a community, like WhatsApp's "Exit community": leave each of its
    /// groups you're in, then the community itself (which takes the
    /// announcements group with it). Returns how many groups were left.
    pub async fn exit_community(&self, community: &str) -> Result<usize> {
        let client = self.client()?;
        let cj = parse_jid(community)?;
        let mine: std::collections::HashSet<String> = client.groups().list_participating().await.map(|v| v.into_iter().map(|g| g.id.to_non_ad_string()).collect()).unwrap_or_default();
        let subs = client.community().get_subgroups(&cj).await.map_err(|e| anyhow!("{e}"))?;
        let mut left = 0;
        let mut announcements = None;
        for g in subs {
            if g.is_default_sub_group {
                announcements = Some(g.id.clone());
                continue;
            }
            if mine.contains(&g.id.to_non_ad_string()) {
                client.groups().leave(g.id.clone()).await.map_err(|e| anyhow!("leaving {}: {e}", g.subject))?;
                left += 1;
            }
        }
        if let Err(e) = client.groups().leave(cj).await {
            // Some servers want the announcements group left instead of the parent.
            let Some(a) = announcements else { return Err(anyhow!("{e}")) };
            client.groups().leave(a).await.map_err(|e2| anyhow!("{e}; {e2}"))?;
        }
        Ok(left)
    }

    /// Deactivate a community (owner only). Its groups stay, as ordinary groups.
    pub async fn deactivate_community(&self, community: &str) -> Result<()> {
        let client = self.client()?;
        client.community().deactivate(parse_jid(community)?).await.map_err(|e| anyhow!("{e}"))
    }

    pub async fn privacy(&self) -> Result<Vec<(String, String)>> {
        let client = self.client()?;
        let res = client.fetch_privacy_settings().await.map_err(|e| anyhow!("{e}"))?;
        Ok(res
            .settings
            .iter()
            .map(|s| (wire(&format!("{:?}", s.category)), wire(&format!("{:?}", s.value))))
            .collect())
    }

    pub async fn set_privacy(&self, category: &str, value: &str) -> Result<()> {
        let client = self.client()?;
        client.set_privacy_setting(privacy_category(category), privacy_value(value)).await.map_err(|e| anyhow!("{e}"))?;
        Ok(())
    }

    pub async fn refresh_blocklist(&self, core: &Core) -> Result<()> {
        let client = self.client()?;
        let list = client.blocking().get_blocklist().await.map_err(|e| anyhow!("{e}"))?;
        let jids: Vec<String> = list.into_iter().map(|e| core.canon(&e.jid.to_non_ad_string())).collect();
        core.store.set_blocked_all(&jids)?;
        core.emit(AppEvent::ChatsChanged);
        Ok(())
    }

    pub async fn set_push_name(&self, name: &str) -> Result<()> {
        let client = self.client()?;
        let _ = client.profile().set_push_name(name).await.map_err(|e| anyhow!("{e}"))?;
        Ok(())
    }

    /// Your About, until you change it.
    pub async fn set_about(&self, core: &Core, text: &str) -> Result<()> {
        self.set_about_for(core, text, "", 0).await
    }

    pub async fn set_photo(&self, core: &Core, path: &std::path::Path) -> Result<()> {
        let client = self.client()?;
        let jpeg = crate::admin::square_jpeg(path)?;
        client.profile().set_profile_picture(jpeg).await.map_err(|e| anyhow!("{e}"))?;
        if let Some(me) = client.pn() {
            self.forget_avatar(core, &me.to_non_ad_string());
        }
        Ok(())
    }

    pub async fn remove_photo(&self, core: &Core) -> Result<()> {
        let client = self.client()?;
        client.profile().remove_profile_picture().await.map_err(|e| anyhow!("{e}"))?;
        if let Some(me) = client.pn() {
            self.forget_avatar(core, &me.to_non_ad_string());
        }
        Ok(())
    }

    pub fn me(&self) -> Option<String> {
        self.client().ok().and_then(|c| c.pn()).map(|j| j.to_non_ad_string())
    }

    /// Both of your ids: the phone number one and the hidden one.
    pub fn my_ids(&self) -> Vec<String> {
        self.client().map(|c| [c.pn(), c.lid()].into_iter().flatten().map(|j| j.to_non_ad_string()).collect()).unwrap_or_default()
    }

    pub fn my_name(&self) -> String {
        self.client().ok().map(|c| c.push_name()).unwrap_or_default()
    }

    /// Report a chat (and optionally block it) to WhatsApp.
    pub async fn report(&self, core: &Core, jid: &str, block: bool) -> Result<()> {
        use whatsapp_rust::wacore::types::spam_report::SpamReportRequest;
        let client = self.client()?;
        let last = core.store.messages(jid, 1, None)?.into_iter().next();
        let mut req = SpamReportRequest::default();
        if let Some(m) = &last {
            req.message_id = m.id.clone();
            req.message_timestamp = m.ts as u64;
        }
        let j = parse_jid(jid)?;
        if jid.ends_with("@g.us") {
            req.group_jid = Some(j.clone());
        } else {
            req.from_jid = Some(j.clone());
        }
        client.send_spam_report(req).await.map_err(|e| anyhow!("{e}"))?;
        if block && !jid.ends_with("@g.us") {
            client.blocking().block(&j).await.map_err(|e| anyhow!("{e}"))?;
            core.store.set_chat_flag(jid, "blocked", 1)?;
        }
        Ok(())
    }

    pub async fn lock_chat(&self, core: &Core, jid: &str, on: bool) -> Result<()> {
        let client = self.client()?;
        let j = parse_jid(jid)?;
        let ca = client.chat_actions();
        if on { ca.lock_chat(&j).await } else { ca.unlock_chat(&j).await }.map_err(|e| anyhow!("{e}"))?;
        core.store.set_chat_flag(jid, "locked", on as i64)?;
        core.emit(AppEvent::ChatsChanged);
        Ok(())
    }

    /// Send a contact card.
    pub async fn send_contact(&self, core: &Core, to: &str, name: &str, jid: &str) -> Result<String> {
        let number = jid.split('@').next().unwrap_or_default();
        let vcard = format!("BEGIN:VCARD\nVERSION:3.0\nFN:{name}\nTEL;type=CELL;waid={number}:+{number}\nEND:VCARD");
        let mut c = wa::message::ContactMessage::default();
        c.display_name = Some(name.to_string());
        c.vcard = Some(vcard);
        let mut msg = wa::Message::default();
        msg.contact_message = MessageField::some(c);
        self.send_message(core, to, msg).await
    }

    pub async fn send_location(&self, core: &Core, to: &str, lat: f64, lon: f64, name: &str) -> Result<String> {
        let mut l = wa::message::LocationMessage::default();
        l.degrees_latitude = Some(lat);
        l.degrees_longitude = Some(lon);
        if !name.is_empty() {
            l.name = Some(name.to_string());
        }
        let mut msg = wa::Message::default();
        msg.location_message = MessageField::some(l);
        self.send_message(core, to, msg).await
    }

    /// `end` is optional (must be after `start`); `place` is a free-text location.
    pub async fn send_event(&self, core: &Core, to: &str, name: &str, description: &str, start: i64, end: Option<i64>, place: &str, call_link: Option<String>) -> Result<String> {
        let client = self.client()?;
        let end = end.filter(|e| *e > start);
        let location = (!place.trim().is_empty()).then(|| {
            let mut l = wa::message::LocationMessage::default();
            l.name = Some(place.trim().to_string());
            l
        });
        let params = whatsapp_rust::EventCreationParams::builder()
            .name(name.to_string())
            .maybe_description((!description.is_empty()).then(|| description.to_string()))
            .start_time(start)
            .maybe_end_time(end)
            .maybe_location(location.clone())
            .maybe_join_link(call_link.clone())
            .build();
        let created = client.events().create(parse_jid(to)?, params).await.map_err(|e| anyhow!("{e}"))?;
        let id = created.send_result().message_id.to_string();
        let mut ev = wa::message::EventMessage::default();
        ev.name = Some(name.to_string());
        ev.description = (!description.is_empty()).then(|| description.to_string());
        ev.start_time = Some(start);
        ev.end_time = end;
        ev.join_link = call_link;
        if let Some(l) = location {
            ev.location = MessageField::some(l);
        }
        let mut msg = wa::Message::default();
        msg.event_message = MessageField::some(ev);
        let me = client.pn().map(|j| j.to_non_ad_string()).unwrap_or_default();
        crate::wa::store_own(core, to, &id, &me, &msg);
        Ok(id)
    }
}

/// Option names of a poll message.
pub fn poll_options(msg: &wa::Message) -> Vec<String> {
    let base = msg.get_base_message();
    [base.poll_creation_message.as_option(), base.poll_creation_message_v2.as_option(), base.poll_creation_message_v3.as_option()]
        .into_iter()
        .flatten()
        .next()
        .map(|p| p.options.iter().filter_map(|o| o.option_name.clone()).collect())
        .unwrap_or_default()
}

/// `ContactBlacklist` -> `contact_blacklist`.
fn wire(debug: &str) -> String {
    let mut out = String::new();
    for (i, c) in debug.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    match out.as_str() {
        "read_receipts" => "readreceipts".into(),
        "group_add" => "groupadd".into(),
        "call_add" => "calladd".into(),
        _ => out,
    }
}

impl WaHandle {
    /// Text with @mentions: `mentions` are the JIDs whose "@number" appears in `text`.
    pub async fn send_with_mentions(&self, core: &Core, jid: &str, text: &str, mentions: &[String]) -> Result<String> {
        let mut ctx = wa::ContextInfo::default();
        ctx.mentioned_jid = mentions.to_vec();
        let mut ext = wa::message::ExtendedTextMessage::default();
        ext.text = Some(text.to_string());
        ext.context_info = MessageField::some(ctx);
        let mut msg = wa::Message::default();
        msg.extended_text_message = MessageField::some(ext);
        self.send_message(core, jid, msg).await
    }
}

impl WaHandle {
    /// "Keep chats archived" (synced setting).
    pub async fn set_keep_archived(&self, on: bool) -> Result<()> {
        let client = self.client()?;
        client.app_state_settings().set_keep_chats_archived(on).await.map_err(|e| anyhow!("{e}"))?;
        Ok(())
    }
}
