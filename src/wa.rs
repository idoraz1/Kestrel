//! WhatsApp connection: runs the multi-device session (whatsapp-rust), turns
//! protocol events into store writes + app events, and executes commands.

use std::sync::{Arc, RwLock};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use whatsapp_rust::prelude::*;

use whatsapp_rust::download::ClientDownloadError;
use whatsapp_rust::{MessageId, MessageRef};

use crate::core::{AppEvent, ConnState, Core};
use crate::store::{Message as StoredMessage, NewMessage};

/// How to send a file.
#[derive(Clone, Default)]
pub struct SendOpts {
    /// Photos in HD (up to 4096 px) instead of standard quality (1600 px).
    pub hd: bool,
    /// An Ogg/Opus recording sent as a voice message, with its length and waveform.
    pub voice: bool,
    pub seconds: u32,
    pub waveform: Vec<u8>,
    /// A photo sent as a sticker (made into a 512×512 WebP first).
    pub sticker: bool,
    /// The message this answers.
    pub quote: Option<Box<StoredMessage>>,
    /// A video's size, length and preview, when whoever sends it already knows them.
    pub video: Option<crate::av::VideoInfo>,
}

/// WhatsApp's "New sticker": the photo fitted into a transparent 512×512
/// square, as lossy WebP kept under 100 KB like the phone's stickers.
pub fn sticker_webp(bytes: &[u8]) -> Result<Vec<u8>> {
    let img = decode_oriented(bytes).map_err(|e| anyhow!("not a readable image: {e}"))?;
    let fitted = img.resize(512, 512, image::imageops::FilterType::Lanczos3).to_rgba8();
    let mut canvas = image::RgbaImage::new(512, 512);
    let (x, y) = ((512 - fitted.width()) / 2, (512 - fitted.height()) / 2);
    image::imageops::overlay(&mut canvas, &fitted, x as i64, y as i64);
    let mut q = 80.0;
    loop {
        let out = webp::Encoder::from_rgba(canvas.as_raw(), 512, 512).encode(q);
        if out.len() <= 100 * 1024 || q <= 30.0 {
            return Ok(out.to_vec());
        }
        q -= 15.0;
    }
}

#[derive(Default)]
pub struct WaHandle {
    client: RwLock<Option<Arc<Client>>>,
    /// Whose online state is followed: how many open groups need it.
    pub(crate) following: std::sync::Mutex<std::collections::HashMap<String, usize>>,
    /// People whose own chat was opened: followed until Kestrel closes.
    pub(crate) keeping: std::sync::Mutex<std::collections::HashSet<String>>,
    /// Tests send here instead of to WhatsApp.
    #[cfg(test)]
    pub(crate) outbox: std::sync::Mutex<Vec<(String, wa::Message)>>,
}

pub(crate) fn parse_jid(s: &str) -> Result<Jid> {
    s.parse().map_err(|e| anyhow!("invalid JID '{s}': {e}"))
}

/// What a stored message points at, enough to address it on the wire.
struct Target {
    chat: Jid,
    sender: Option<Jid>,
    id: MessageId,
    from_me: bool,
}

impl Target {
    fn of(msg: &StoredMessage) -> Result<Self> {
        let chat = parse_jid(&msg.chat_jid)?;
        let sender = if !msg.from_me && msg.chat_jid.ends_with("@g.us") { msg.sender.parse().ok() } else { None };
        Ok(Self { chat, sender, id: MessageId::new(&msg.id).map_err(|e| anyhow!("{e}"))?, from_me: msg.from_me })
    }
    fn r#ref(&self) -> Result<MessageRef<'_>> {
        MessageRef::new(&self.chat, self.id.clone(), self.sender.as_ref(), self.from_me).map_err(|e| anyhow!("{e}"))
    }
}

/// The original protobuf of a stored message, or a plain-text stand-in.
pub fn decode_raw(msg: &StoredMessage) -> Option<wa::Message> {
    msg.raw.as_deref().and_then(|b| wa::Message::decode_from_slice(b).ok())
}

impl WaHandle {
    pub(crate) fn client(&self) -> Result<Arc<Client>> {
        self.client
            .read()
            .unwrap()
            .clone()
            .filter(|c| c.is_logged_in())
            .ok_or_else(|| anyhow!("WhatsApp is not connected"))
    }

    pub async fn send_text(&self, core: &Core, jid: &str, text: &str) -> Result<String> {
        self.send_message(core, jid, wa::Message::text(text)).await
    }

    /// Send any message and store our own copy (sent messages don't come back as events).
    pub async fn send_message(&self, core: &Core, jid: &str, message: wa::Message) -> Result<String> {
        #[cfg(test)]
        if let Ok(mut out) = self.outbox.lock() {
            out.push((jid.to_string(), message.clone()));
            return Ok(format!("TEST{}", out.len()));
        }
        let client = self.client()?;
        let to = parse_jid(jid)?;
        let res = client.send_message(to, message.clone()).await.map_err(|e| anyhow!("send failed: {e}"))?;
        let id = res.message_id.to_string();
        let me = client.pn().map(|j| j.to_non_ad_string()).unwrap_or_default();
        store_own(core, jid, &id, &me, &message);
        Ok(id)
    }

    /// Reply to `quoted` with text.
    pub async fn reply(&self, core: &Core, quoted: &StoredMessage, text: &str) -> Result<String> {
        self.reply_to(core, quoted, &quoted.chat_jid.clone(), text, &[]).await
    }

    /// Reply to `quoted` in chat `to` (another chat = "reply privately", or a status reply).
    /// `mentions`: the people whose "@number" is in the text.
    pub async fn reply_to(&self, core: &Core, quoted: &StoredMessage, to: &str, text: &str, mentions: &[String]) -> Result<String> {
        let mut ctx = self.quote_context(quoted, to)?;
        ctx.mentioned_jid = mentions.to_vec();
        let mut ext = wa::message::ExtendedTextMessage::default();
        ext.text = Some(text.to_string());
        ext.context_info = MessageField::some(ctx);
        let mut msg = wa::Message::default();
        msg.extended_text_message = MessageField::some(ext);
        self.send_message(core, to, msg).await
    }

    /// What marks a message as an answer to `quoted`, when it's sent to `to`.
    pub(crate) fn quote_context(&self, quoted: &StoredMessage, to: &str) -> Result<wa::ContextInfo> {
        let chat = parse_jid(&quoted.chat_jid)?;
        let target = parse_jid(to)?;
        let author: Jid = if quoted.from_me {
            self.client()?.pn().map(|j| j.to_non_ad()).ok_or_else(|| anyhow!("own number unknown"))?
        } else if quoted.chat_jid.ends_with("@g.us") || quoted.chat_jid.ends_with("@broadcast") {
            parse_jid(&quoted.sender)?
        } else {
            chat.clone()
        };
        let original = decode_raw(quoted).unwrap_or_else(|| wa::Message::text(quoted.text.clone()));
        Ok(whatsapp_rust::proto_helpers::build_quote_context_with_info(quoted.id.clone(), &author, &chat, &target, &original))
    }

    pub async fn mark_read(&self, core: &Core, jid: &str) -> Result<usize> {
        let client = self.client()?;
        let chat: Jid = parse_jid(jid)?;
        // "Marked as unread" is a flag of its own on the phone: take that off too.
        if core.store.get_chat(jid)?.is_some_and(|c| c.unread < 0) {
            if let Err(e) = client.chat_actions().mark_chat_as_read(&chat, true, None).await {
                log::debug!("mark read: {e}");
            }
        }
        let unread = core.store.unread_incoming(jid, 1000)?;
        if unread.is_empty() {
            return Ok(0);
        }
        if jid.ends_with("@g.us") {
            // Group receipts are sent per original sender.
            let mut by_sender: std::collections::BTreeMap<&str, Vec<&str>> = Default::default();
            for m in &unread {
                by_sender.entry(m.sender.as_str()).or_default().push(m.id.as_str());
            }
            for (sender, ids) in by_sender {
                let sender: Option<Jid> = sender.parse().ok();
                client.mark_as_read(&chat, sender.as_ref(), &ids).await.map_err(|e| anyhow!("{e}"))?;
            }
        } else {
            let ids: Vec<&str> = unread.iter().map(|m| m.id.as_str()).collect();
            client.mark_as_read(&chat, None, &ids).await.map_err(|e| anyhow!("{e}"))?;
        }
        Ok(unread.len())
    }

    /// Ask the phone for up to 50 messages from before the oldest one here. They come as a
    /// history sync, if the phone is online.
    pub async fn older_from_phone(&self, core: &Core, jid: &str) -> Result<()> {
        self.ask_history(core, jid, true).await
    }

    /// Once per chat: the ticks kept by earlier versions were guesses, so let the phone say how
    /// far the last 50 messages of this chat got.
    pub async fn recheck_ticks(&self, core: &Core, jid: &str) {
        if self.client().is_err() || !core.store.take_recheck(jid) {
            return;
        }
        if let Err(e) = self.ask_history(core, jid, false).await {
            log::info!("asking the phone for a chat's ticks: {e}");
            core.store.want_recheck(jid);
        }
    }

    /// Ask the phone for the 50 messages from before this one. For those already here it brings
    /// what they lack: the first versions of Kestrel didn't keep the data of photos and sounds.
    pub async fn history_before(&self, core: &Core, jid: &str, id: &str) -> Result<()> {
        let m = core.message(jid, id)?;
        self.fetch_history(jid, &m.id, m.from_me, m.ts).await
    }

    async fn ask_history(&self, core: &Core, jid: &str, oldest: bool) -> Result<()> {
        let (id, mine, ts) = core.store.edge(jid, oldest)?.ok_or_else(|| anyhow!("no messages in this chat yet"))?;
        self.fetch_history(jid, &id, mine, ts).await
    }

    async fn fetch_history(&self, jid: &str, id: &str, mine: bool, ts: i64) -> Result<()> {
        let client = self.client()?;
        client.fetch_message_history(&parse_jid(jid)?, id, mine, ts * 1000, 50).await.map_err(|e| anyhow!("{e}"))?;
        Ok(())
    }

    /// Add a chat to WhatsApp's Favorites or take it out, on the phone and everywhere.
    pub async fn set_favorite(&self, core: &Core, jid: &str, on: bool) -> Result<()> {
        let client = self.client()?;
        // WhatsApp keeps one list and every change replaces all of it: never write before having read it.
        if !core.data_dir.join(FAVORITES_SYNCED).exists() && !read_favorites(core, &client).await {
            bail!("couldn't read your favorites from WhatsApp yet, try again in a minute");
        }
        let list = with_favorite(core.store.favorites()?, jid, on, core.lid_for(jid));
        let mut action = wa::sync_action_value::FavoritesAction::default();
        action.favorites = list
            .iter()
            .map(|(id, _)| {
                let mut f = wa::sync_action_value::favorites_action::Favorite::default();
                f.id = Some(id.clone());
                f
            })
            .collect();
        let mut value = wa::SyncActionValue::default();
        value.favorites_action = MessageField::some(action);
        value.timestamp = Some(chrono::Utc::now().timestamp_millis());
        client.send_app_state_action(&whatsapp_rust::schemas::FAVORITES, &[], &value).await.map_err(|e| anyhow!("{e}"))?;
        core.store.set_favorites(&list)?;
        core.emit(AppEvent::ChatsChanged);
        Ok(())
    }

    /// Link by phone number instead of scanning: the code to type on the phone, under "Linked
    /// devices" → "Link with phone number instead".
    pub async fn link_by_phone(&self, phone: &str) -> Result<String> {
        let digits: String = phone.chars().filter(char::is_ascii_digit).collect();
        let digits = digits.trim_start_matches("00");
        if !(8..=15).contains(&digits.len()) || digits.starts_with('0') {
            bail!("write the whole number with the country code, like +972 50 123 4567");
        }
        let client = self.client()?;
        let how = whatsapp_rust::pair_code::PairCodeOptions { phone_number: digits.to_string(), ..Default::default() };
        let code = client.pair_with_code(how).await.map_err(|e| anyhow!("WhatsApp gave no code: {e}"))?;
        // as the phone shows its boxes: two times four
        Ok(if code.len() == 8 && code.is_ascii() { format!("{}-{}", &code[..4], &code[4..]) } else { code })
    }

    /// Tell the sender we listened to their voice message (blue microphone).
    pub async fn mark_played(&self, msg: &StoredMessage) -> Result<()> {
        let client = self.client()?;
        let chat: Jid = parse_jid(&msg.chat_jid)?;
        let sender: Option<Jid> = if msg.chat_jid.ends_with("@g.us") { msg.sender.parse().ok() } else { None };
        client.mark_as_played(&chat, sender.as_ref(), &[msg.id.as_str()]).await.map_err(|e| anyhow!("{e}"))?;
        Ok(())
    }

    pub async fn forward(&self, core: &Core, msg: &StoredMessage, to: &str) -> Result<String> {
        let original = decode_raw(msg).unwrap_or_else(|| wa::Message::text(msg.text.clone()));
        let fwd = original.get_base_message().prepare_for_forward();
        self.send_message(core, to, fwd).await
    }

    pub async fn edit(&self, core: &Core, msg: &StoredMessage, text: &str) -> Result<()> {
        if msg.chat_jid.ends_with("@newsletter") {
            self.change_channel_post(msg, Some(text)).await?;
            core.store.set_edited(&msg.chat_jid, &msg.id, text)?;
            return Ok(());
        }
        let client = self.client()?;
        client
            .edit_message_raw(parse_jid(&msg.chat_jid)?, msg.id.clone(), wa::Message::text(text), whatsapp_rust::EditOptions::default())
            .await
            .map_err(|e| anyhow!("edit failed: {e}"))?;
        core.store.set_edited(&msg.chat_jid, &msg.id, text)?;
        Ok(())
    }

    pub async fn revoke(&self, core: &Core, msg: &StoredMessage) -> Result<()> {
        if msg.chat_jid.ends_with("@newsletter") {
            self.change_channel_post(msg, None).await?;
            core.store.set_deleted(&msg.chat_jid, &msg.id)?;
            return Ok(());
        }
        let client = self.client()?;
        let t = Target::of(msg)?;
        client.revoke_message(&t.r#ref()?).await.map_err(|e| anyhow!("delete failed: {e}"))?;
        core.store.set_deleted(&msg.chat_jid, &msg.id)?;
        Ok(())
    }

    pub async fn delete_for_me(&self, core: &Core, msg: &StoredMessage) -> Result<()> {
        if let Ok(client) = self.client() {
            let t = Target::of(msg)?;
            client
                .chat_actions()
                .delete_message_for_me(&t.r#ref()?, true, Some(msg.ts))
                .await
                .map_err(|e| anyhow!("delete failed: {e}"))?;
        }
        core.store.delete_message(&msg.chat_jid, &msg.id)?;
        Ok(())
    }

    pub async fn star(&self, core: &Core, msg: &StoredMessage, on: bool) -> Result<()> {
        let client = self.client()?;
        let t = Target::of(msg)?;
        let r = t.r#ref()?;
        let res = if on { client.chat_actions().star_message(&r).await } else { client.chat_actions().unstar_message(&r).await };
        res.map_err(|e| anyhow!("star failed: {e}"))?;
        core.store.set_starred(&msg.chat_jid, &msg.id, on)?;
        Ok(())
    }

    pub async fn pin_message(&self, msg: &StoredMessage, on: bool) -> Result<()> {
        self.pin_for(msg, if on { 7 } else { 0 }).await
    }

    /// Pin for 1, 7 or 30 days (0 = unpin).
    pub async fn pin_for(&self, msg: &StoredMessage, days: u32) -> Result<()> {
        let on = days > 0;
        let client = self.client()?;
        let t = Target::of(msg)?;
        let r = t.r#ref()?;
        if on {
            let d = match days {
                1 => whatsapp_rust::PinDuration::Hours24,
                30 => whatsapp_rust::PinDuration::Days30,
                _ => whatsapp_rust::PinDuration::Days7,
            };
            client.pin_message(&r, d).await.map_err(|e| anyhow!("pin failed: {e}"))?;
        } else {
            client.unpin_message(&r).await.map_err(|e| anyhow!("unpin failed: {e}"))?;
        }
        Ok(())
    }

    pub async fn react(&self, msg: &StoredMessage, emoji: &str) -> Result<()> {
        let client = self.client()?;
        let chat: Jid = parse_jid(&msg.chat_jid)?;
        let mut key = wa::MessageKey::default();
        key.remote_jid = Some(msg.chat_jid.clone());
        key.from_me = Some(msg.from_me);
        key.id = Some(msg.id.clone());
        if msg.chat_jid.ends_with("@g.us") && !msg.from_me {
            key.participant = Some(msg.sender.clone());
        }
        client.send_reaction_raw(chat, key, emoji).await.map_err(|e| anyhow!("react failed: {e}"))?;
        Ok(())
    }

    pub async fn chat_action(&self, core: &Core, jid: &str, action: ChatAction) -> Result<()> {
        let client = self.client()?;
        let j = parse_jid(jid)?;
        let ca = client.chat_actions();
        let err = |e: whatsapp_rust::AppStateError| anyhow!("{e}");
        match action {
            ChatAction::Archive(on) => {
                if on { ca.archive_chat(&j, None).await } else { ca.unarchive_chat(&j, None).await }.map_err(err)?;
                core.store.upsert_chat_meta(jid, None, None, None, Some(on), None)?;
            }
            ChatAction::Pin(on) => {
                if on { ca.pin_chat(&j).await } else { ca.unpin_chat(&j).await }.map_err(err)?;
                core.store.upsert_chat_meta(jid, None, None, None, None, Some(on))?;
            }
            ChatAction::Mute(until) => {
                match until {
                    0 => ca.unmute_chat(&j).await,
                    -1 => ca.mute_chat(&j).await,
                    t => ca.mute_chat_until(&j, t * 1000).await,
                }
                .map_err(err)?;
                core.store.set_muted(jid, until)?;
            }
            ChatAction::MarkUnread => {
                ca.mark_chat_as_read(&j, false, None).await.map_err(err)?;
                core.store.set_unread(jid, -1)?;
            }
            ChatAction::Clear => {
                ca.clear_chat_with_options(&j, whatsapp_rust::ClearChatOptions::default(), None).await.map_err(err)?;
                core.store.clear_chat(jid, false)?;
            }
            ChatAction::Delete => {
                ca.delete_chat(&j, true, None).await.map_err(err)?;
                core.store.clear_chat(jid, true)?;
            }
            ChatAction::Block(on) => {
                let b = client.blocking();
                if on { b.block(&j).await } else { b.unblock(&j).await }.map_err(|e| anyhow!("{e}"))?;
            }
            ChatAction::Leave => {
                client.groups().leave(j).await.map_err(|e| anyhow!("{e}"))?;
            }
        }
        core.emit(AppEvent::ChatsChanged);
        Ok(())
    }

    /// Download a message's media into Kestrel's media folder (once) and return the file.
    pub async fn download(&self, core: &Core, msg: &StoredMessage) -> Result<std::path::PathBuf> {
        if !msg.media_path.is_empty() && std::path::Path::new(&msg.media_path).exists() {
            return Ok(msg.media_path.clone().into());
        }
        let original = decode_raw(msg).ok_or_else(|| anyhow!("this media arrived before Kestrel kept originals: open it on your phone"))?;
        let client = self.client()?;
        let (bytes, ext) = match fetch_media(&client, original.get_base_message()).await? {
            (Ok(b), ext) => (b, ext),
            // gone from WhatsApp's servers (they keep files a few weeks): ask the phone for it
            (Err(ClientDownloadError::ReferenceRejected(_) | ClientDownloadError::NoHostsAfterRefresh(_)), _) if !msg.chat_jid.ends_with("@newsletter") => {
                let fresh = self.ask_phone_for_file(msg, &original).await?;
                let (res, ext) = fetch_media(&client, &fresh).await?;
                (res.map_err(|e| anyhow!("download failed: {e}"))?, ext)
            }
            (Err(e), _) => return Err(anyhow!("download failed (the sender may need to resend it): {e}")),
        };
        let dir = core.data_dir.join("media");
        std::fs::create_dir_all(&dir)?;
        let safe: String = msg.id.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        let path = dir.join(format!("{safe}.{ext}"));
        std::fs::write(&path, &bytes)?;
        core.store.set_media_path(&msg.chat_jid, &msg.id, &path.to_string_lossy())?;
        Ok(path)
    }

    /// The sound that comes with a sticker. Downloaded once, on the first play.
    pub async fn sticker_sound(&self, core: &Core, msg: &StoredMessage) -> Result<std::path::PathBuf> {
        let dir = core.data_dir.join("cache").join("audio");
        std::fs::create_dir_all(&dir)?;
        let safe: String = msg.id.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        let path = dir.join(format!("{safe}-sound.ogg"));
        if path.exists() {
            return Ok(path);
        }
        let original = decode_raw(msg).ok_or_else(|| anyhow!("this sticker has no sound"))?;
        let sticker = original.get_base_message().sticker_message.as_option();
        let Some(wa::message::sticker_message::Audio::AudioMessage(sound)) = sticker.and_then(|s| s.audio.as_ref()) else {
            bail!("this sticker has no sound");
        };
        let bytes = self.client()?.download(&**sound, whatsapp_rust::download::DownloadLimits::default()).await.map_err(|e| anyhow!("couldn't get the sticker's sound: {e}"))?;
        std::fs::write(&path, &bytes)?;
        Ok(path)
    }

    /// Send a file from disk: photos and videos as media, everything else as a document.
    pub async fn send_file(&self, core: &Core, jid: &str, path: &std::path::Path, caption: &str, mut opts: SendOpts) -> Result<String> {
        // first of all: if the message it answers can't be quoted, nothing is uploaded for nothing
        let quote = opts.quote.take().map(|q| self.quote_context(&q, jid)).transpose()?;
        // A sticker is made from the photo first, and that WebP is what's sent and kept.
        let made;
        let path = if opts.sticker {
            let bytes = std::fs::read(path)?;
            let webp = tokio::task::spawn_blocking(move || sticker_webp(&bytes)).await??;
            let dir = core.data_dir.join("outgoing");
            std::fs::create_dir_all(&dir)?;
            made = dir.join(format!("sticker-{}.webp", chrono::Utc::now().timestamp_millis()));
            std::fs::write(&made, webp)?;
            made.as_path()
        } else {
            path
        };
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let mut msg = self.media_message(path, caption, opts).await?;
        if let Some(ctx) = quote {
            msg.set_context_info(ctx);
        }
        let id = self.send_message(core, jid, msg).await?;
        // Keep the original next to the others so it opens without a download.
        if let Ok(Some(stored)) = core.store.find_message(jid, &id) {
            let dir = core.data_dir.join("media");
            let _ = std::fs::create_dir_all(&dir);
            let safe: String = id.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
            let dest = dir.join(format!("{safe}.{}", if ext.is_empty() { "bin" } else { &ext }));
            if std::fs::copy(path, &dest).is_ok() {
                let _ = core.store.set_media_path(&stored.chat_jid, &id, &dest.to_string_lossy());
            }
        }
        Ok(id)
    }

    /// Upload a file and build its message: photos and videos as media, the rest as documents.
    pub(crate) async fn media_message(&self, path: &std::path::Path, caption: &str, opts: SendOpts) -> Result<wa::Message> {
        use whatsapp_rust::wacore::download::MediaType;
        let client = self.client()?;
        let bytes = std::fs::read(path)?;
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "file".into());
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let caption = (!caption.trim().is_empty()).then(|| caption.trim().to_string());
        let mime = mime_for(&ext);
        let kind = match ext.as_str() {
            "jpg" | "jpeg" | "png" | "webp" => MediaType::Image,
            "mp4" | "mov" | "3gp" | "m4v" => MediaType::Video,
            "ogg" | "opus" | "mp3" | "m4a" | "aac" | "wav" => MediaType::Audio,
            _ => MediaType::Document,
        };
        let mut msg = wa::Message::default();
        if opts.sticker {
            // already a 512×512 WebP (see `send_file`)
            let up = client.upload(bytes, MediaType::Sticker, Default::default()).await.map_err(|e| anyhow!("upload failed: {e}"))?;
            let mut m = wa::message::StickerMessage::default();
            m.url = Some(up.url);
            m.direct_path = Some(up.direct_path);
            m.media_key = Some(up.media_key.to_vec());
            m.file_enc_sha256 = Some(up.file_enc_sha256.to_vec());
            m.file_sha256 = Some(up.file_sha256.to_vec());
            m.file_length = Some(up.file_length);
            m.media_key_timestamp = Some(up.media_key_timestamp);
            m.mimetype = Some("image/webp".into());
            m.width = Some(512);
            m.height = Some(512);
            m.is_animated = Some(false);
            m.sticker_sent_ts = Some(chrono::Utc::now().timestamp_millis());
            msg.sticker_message = MessageField::some(m);
            return Ok(msg);
        }
        if matches!(kind, MediaType::Image) {
            // WhatsApp expects JPEG photos with a small inline preview. Standard quality is
            // 1600 px on the long side, HD up to 4096 px, the right way up.
            let img = decode_oriented(&bytes).map_err(|e| anyhow!("not a readable image: {e}"))?;
            let (max, quality) = if opts.hd { (4096, 90) } else { (1600, 80) };
            let img = if img.width().max(img.height()) > max { img.resize(max, max, image::imageops::FilterType::Triangle) } else { img };
            let mut jpeg = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, quality).encode_image(&img.to_rgb8())?;
            let mut thumb = Vec::new();
            img.thumbnail(96, 96).to_rgb8().write_to(&mut std::io::Cursor::new(&mut thumb), image::ImageFormat::Jpeg)?;
            let up = client.upload(jpeg, MediaType::Image, Default::default()).await.map_err(|e| anyhow!("upload failed: {e}"))?;
            let mut m = wa::message::ImageMessage::default();
            m.url = Some(up.url);
            m.direct_path = Some(up.direct_path);
            m.media_key = Some(up.media_key.to_vec());
            m.file_enc_sha256 = Some(up.file_enc_sha256.to_vec());
            m.file_sha256 = Some(up.file_sha256.to_vec());
            m.file_length = Some(up.file_length);
            m.media_key_timestamp = Some(up.media_key_timestamp);
            m.mimetype = Some("image/jpeg".into());
            m.width = Some(img.width());
            m.height = Some(img.height());
            m.jpeg_thumbnail = Some(thumb);
            m.caption = caption;
            msg.image_message = MessageField::some(m);
        } else {
            // Videos carry a preview, their size and length, like the phone sends them.
            let vinfo = if !matches!(kind, MediaType::Video) {
                None
            } else if opts.video.is_some() {
                opts.video.clone()
            } else {
                let p = path.to_path_buf();
                tokio::task::spawn_blocking(move || crate::av::video_info(&p).ok()).await.ok().flatten()
            };
            let up = client.upload(bytes, kind, Default::default()).await.map_err(|e| anyhow!("upload failed: {e}"))?;
            match kind {
                MediaType::Video => {
                    let mut m = wa::message::VideoMessage::default();
                    m.url = Some(up.url);
                    m.direct_path = Some(up.direct_path);
                    m.media_key = Some(up.media_key.to_vec());
                    m.file_enc_sha256 = Some(up.file_enc_sha256.to_vec());
                    m.file_sha256 = Some(up.file_sha256.to_vec());
                    m.file_length = Some(up.file_length);
                    m.media_key_timestamp = Some(up.media_key_timestamp);
                    m.streaming_sidecar = up.streaming_sidecar;
                    m.mimetype = Some(mime.into());
                    m.caption = caption;
                    if let Some(v) = vinfo {
                        if v.width > 0 && v.height > 0 {
                            m.width = Some(v.width);
                            m.height = Some(v.height);
                        }
                        if v.seconds > 0 {
                            m.seconds = Some(v.seconds);
                        }
                        if !v.thumb.is_empty() {
                            m.jpeg_thumbnail = Some(v.thumb);
                        }
                    }
                    msg.video_message = MessageField::some(m);
                }
                MediaType::Audio => {
                    let mut m = wa::message::AudioMessage::default();
                    m.url = Some(up.url);
                    m.direct_path = Some(up.direct_path);
                    m.media_key = Some(up.media_key.to_vec());
                    m.file_enc_sha256 = Some(up.file_enc_sha256.to_vec());
                    m.file_sha256 = Some(up.file_sha256.to_vec());
                    m.file_length = Some(up.file_length);
                    m.media_key_timestamp = Some(up.media_key_timestamp);
                    m.streaming_sidecar = up.streaming_sidecar;
                    m.mimetype = Some(mime.into());
                    if opts.voice {
                        m.ptt = Some(true);
                        m.mimetype = Some("audio/ogg; codecs=opus".into());
                        m.seconds = Some(opts.seconds.max(1));
                        if !opts.waveform.is_empty() {
                            m.waveform = Some(opts.waveform.clone());
                        }
                    }
                    msg.audio_message = MessageField::some(m);
                }
                _ => {
                    let mut m = wa::message::DocumentMessage::default();
                    m.url = Some(up.url);
                    m.direct_path = Some(up.direct_path);
                    m.media_key = Some(up.media_key.to_vec());
                    m.file_enc_sha256 = Some(up.file_enc_sha256.to_vec());
                    m.file_sha256 = Some(up.file_sha256.to_vec());
                    m.file_length = Some(up.file_length);
                    m.media_key_timestamp = Some(up.media_key_timestamp);
                    m.mimetype = Some(mime.into());
                    m.file_name = Some(name.clone());
                    m.title = Some(name.clone());
                    m.caption = caption;
                    msg.document_message = MessageField::some(m);
                }
            }
        }
        Ok(msg)
    }

    /// Replay every app-state collection: brings back saved names, mutes, pins, archives, stars.
    pub async fn resync_all(&self, core: &Core) -> Result<()> {
        let client = self.client()?;
        sync_app_state(core, &client, true).await;
        Ok(())
    }

    pub async fn logout(&self) {
        let client = self.client.read().unwrap().clone();
        if let Some(c) = client {
            let _ = c.logout().await;
        }
    }
}

/// Marks that WhatsApp's own Favorites list has been read at least once.
const FAVORITES_SYNCED: &str = "favorites_synced";

/// The favorites with `jid` added at the end or taken out, ids written the way the list has them.
fn with_favorite(mut list: Vec<(String, String)>, jid: &str, on: bool, lid: Option<String>) -> Vec<(String, String)> {
    let hidden = list.iter().any(|(id, _)| id.ends_with("@lid"));
    let had = list.iter().any(|(_, j)| j == jid);
    if !on {
        list.retain(|(_, j)| j != jid);
    } else if !had {
        list.push((lid.filter(|_| hidden).unwrap_or_else(|| jid.to_string()), jid.to_string()));
    }
    list
}

/// Replay the collection the favorites are in. The list itself arrives as an event.
async fn read_favorites(core: &Core, client: &Client) -> bool {
    use whatsapp_rust::WAPatchName;
    match client.resync_app_state_collection(WAPatchName::RegularHigh).await {
        Ok(r) if r.synced.contains(&WAPatchName::RegularHigh) => {
            // let the events in before anyone changes the list
            tokio::time::sleep(Duration::from_secs(3)).await;
            let _ = std::fs::write(core.data_dir.join(FAVORITES_SYNCED), b"ok");
            log::info!("favorites: {} chats", core.store.favorites().map(|v| v.len()).unwrap_or(0));
            core.emit(AppEvent::ChatsChanged);
            true
        }
        Ok(_) => {
            log::warn!("favorites: not synced yet, will try again");
            false
        }
        Err(e) => {
            log::warn!("favorites: {e}");
            false
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum ChatAction {
    Archive(bool),
    Pin(bool),
    /// Unix seconds; 0 = unmute, -1 = forever.
    Mute(i64),
    MarkUnread,
    Clear,
    Delete,
    Block(bool),
    Leave,
}

/// Download whatever file a message carries; the second half is its file extension.
async fn fetch_media(client: &Client, base: &wa::Message) -> Result<(std::result::Result<Vec<u8>, ClientDownloadError>, String)> {
    let limits = whatsapp_rust::download::DownloadLimits::default();
    Ok(if let Some(m) = base.image_message.as_option() {
        (client.download(m, limits).await, ext_for(m.mimetype.as_deref(), "jpg"))
    } else if let Some(m) = base.video_message.as_option() {
        (client.download(m, limits).await, ext_for(m.mimetype.as_deref(), "mp4"))
    } else if let Some(m) = base.audio_message.as_option() {
        (client.download(m, limits).await, ext_for(m.mimetype.as_deref(), "ogg"))
    } else if let Some(m) = base.sticker_message.as_option() {
        (client.download(m, limits).await, "webp".to_string())
    } else if let Some(m) = base.document_message.as_option() {
        let ext = m
            .file_name
            .as_deref()
            .and_then(|n| n.rsplit_once('.').map(|(_, e)| e.to_string()))
            .unwrap_or_else(|| ext_for(m.mimetype.as_deref(), "bin"));
        (client.download(m, limits).await, ext)
    } else {
        return Err(anyhow!("this message has no media"));
    })
}

/// Decode a photo the right way up (phones store the rotation in EXIF).
fn decode_oriented(bytes: &[u8]) -> image::ImageResult<image::DynamicImage> {
    use image::ImageDecoder as _;
    let mut dec = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?.into_decoder()?;
    let orientation = dec.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(dec)?;
    img.apply_orientation(orientation);
    Ok(img)
}

fn ext_for(mime: Option<&str>, fallback: &str) -> String {
    let m = mime.unwrap_or("").split(';').next().unwrap_or("").trim();
    match m {
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "video/mp4" => "mp4",
        "video/quicktime" => "mov",
        "audio/ogg" => "ogg",
        "audio/mpeg" => "mp3",
        "audio/mp4" => "m4a",
        "audio/aac" => "aac",
        "application/pdf" => "pdf",
        _ => fallback,
    }
    .to_string()
}

fn mime_for(ext: &str) -> &'static str {
    match ext {
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "3gp" => "video/3gpp",
        "ogg" | "opus" => "audio/ogg; codecs=opus",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "wav" => "audio/wav",
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        "zip" => "application/zip",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
}

/// Store a message we just sent from this device.
pub(crate) fn store_own(core: &Core, jid: &str, id: &str, me: &str, message: &wa::Message) {
    let Some(x) = extract(message) else { return };
    let raw = message.encode_to_vec();
    let ts = chrono::Utc::now().timestamp();
    let row = NewMessage {
        chat_jid: jid,
        id,
        sender: me,
        sender_name: "You",
        from_me: true,
        ts,
        kind: x.kind,
        text: &x.text,
        raw: &raw,
        quoted_id: &x.quoted_id,
        quoted_text: &x.quoted_text,
        quoted_sender: &x.quoted_sender,
        forwarded: x.forwarded,
        status: 1,
    };
    if let Err(e) = core.store.insert_messages(&[row], false) {
        log::error!("storing sent message: {e}");
    }
    if let Ok(Some(m)) = core.store.find_message(jid, id) {
        core.emit(AppEvent::Message(m));
    }
    core.emit(AppEvent::ChatsChanged);
}

/// Runs forever: connect, handle events, and on logout wipe the session and
/// start over with a fresh QR code.
pub async fn run(core: Arc<Core>) {
    loop {
        let session_path = core.data_dir.join("session.db");
        core.set_conn(ConnState::Connecting);
        let store = match SqliteStore::open(session_path.to_string_lossy().as_ref()).await {
            Ok(s) => s,
            Err(e) => {
                log::error!("opening session store: {e}");
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            }
        };

        let c = core.clone();
        let mut bot = Bot::builder().with_backend(store);
        if crate::web::is_server() {
            // so you can tell it from your PC under "Linked devices"
            bot = bot.with_device_props(whatsapp_rust::wacore::store::DevicePropsOverride::new().with_os("Kestrel server"));
        }
        let bot = bot
            .on_event(move |event, client| {
                let core = c.clone();
                async move { handle_event(&core, &event, &client).await }
            })
            .build()
            .await;

        let bot = match bot {
            Ok(b) => b,
            Err(e) => {
                log::error!("building WhatsApp client: {e}");
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            }
        };
        *core.wa.client.write().unwrap() = Some(bot.client());
        let outcome = bot.run().await;
        log::warn!("WhatsApp session ended: {outcome:?}");
        *core.wa.client.write().unwrap() = None;

        if core.conn_state() == ConnState::LoggedOut {
            // Unlinked from the phone: drop the dead session so the next loop shows a new QR.
            for suffix in ["", "-wal", "-shm"] {
                let _ = std::fs::remove_file(core.data_dir.join(format!("session.db{suffix}")));
            }
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// Up to when a clear or delete reaches: the last message it covered, else when it was done.
/// None when the sync doesn't say; then nothing is removed.
fn cleared_until(range: Option<&wa::sync_action_value::SyncActionMessageRange>, done_at: Option<i64>) -> Option<i64> {
    let last = range.and_then(|r| r.last_message_timestamp).filter(|t| *t > 0).map(|t| if t > 100_000_000_000 { t / 1000 } else { t });
    last.or(done_at).filter(|t| *t > 0)
}

async fn handle_event(core: &Arc<Core>, event: &Event, client: &Arc<Client>) {
    match event {
        Event::PairingQrCode(qr) => core.set_conn(ConnState::Qr { code: qr.code.clone() }),
        Event::Connected(_) => {
            let me = client.pn().map(|j| j.to_non_ad_string()).unwrap_or_default();
            core.set_conn(ConnState::Connected { me });
            let core = core.clone();
            let client = client.clone();
            tokio::spawn(async move {
                sync_group_names(&core, &client).await;
                if let Err(e) = core.wa.refresh_blocklist(&core).await {
                    log::debug!("blocklist: {e}");
                }
                sync_app_state(&core, &client, false).await;
                resolve_lids(&core, &client).await;
            });
        }
        Event::Disconnected(_) => {
            if !matches!(core.conn_state(), ConnState::LoggedOut | ConnState::Qr { .. }) {
                core.set_conn(ConnState::Connecting);
            }
        }
        Event::LoggedOut(_) => core.set_conn(ConnState::LoggedOut),
        Event::Messages(batch) => {
            struct Row {
                chat: String,
                id: String,
                sender: String,
                sender_name: String,
                from_me: bool,
                ts: i64,
                x: Extracted,
                raw: Vec<u8>,
            }
            let mut rows: Vec<Row> = Vec::new();
            let mut changed = false;
            for m in batch {
                let info = &m.info;
                learn_from_source(core, &info.source);
                let chat = core.canon(&canonical_chat(&info.source));
                let sender = core.canon(&info.source.sender.to_non_ad_string());
                let base = m.message.get_base_message();
                if let Some(u) = base.poll_update_message.as_option() {
                    let (core2, chat2, voter, u) = (core.clone(), chat.clone(), if info.source.is_from_me {
                        client.pn().map(|j| j.to_non_ad_string()).unwrap_or_default()
                    } else {
                        info.source.sender.to_non_ad_string()
                    }, u.clone());
                    tokio::spawn(async move { core2.wa.record_vote(&core2, &chat2, &voter, &u).await });
                    continue;
                }
                if let Some(p) = base.pin_in_chat_message.as_option() {
                    use whatsapp_rust::waproto::whatsapp::message::pin_in_chat_message::Type as PinType;
                    let id = p.key.as_option().and_then(|k| k.id.clone()).unwrap_or_default();
                    let pinned = if p.r#type == Some(PinType::PIN_FOR_ALL) { id } else { String::new() };
                    let _ = core.store.set_pinned_msg(&chat, &pinned);
                    changed = true;
                    continue;
                }
                if let Some(r) = base.reaction_message.as_option().filter(|_| !info.source.is_from_me) {
                    let id = r.key.as_option().and_then(|k| k.id.clone()).unwrap_or_default();
                    let emoji = r.text.clone().unwrap_or_default();
                    if !emoji.is_empty() {
                        if let Ok(Some(t)) = core.store.find_message(&chat, &id) {
                            if t.from_me {
                                let _ = core.store.set_reacted(&chat, &emoji);
                                core.emit(AppEvent::Reaction { chat: chat.clone(), sender: sender.clone(), emoji, text: t.text.clone() });
                            }
                        }
                    }
                }
                if apply_protocol(core, &chat, &sender, info.source.is_from_me, &m.message) {
                    changed = true;
                    continue;
                }
                let Some(x) = extract(&m.message) else { continue };
                let push = info.push_name.to_string();
                if !info.source.is_from_me && !push.is_empty() {
                    let _ = core.store.upsert_contact(&sender, None, Some(&push));
                    if !info.source.is_group {
                        let _ = core.store.upsert_contact(&chat, None, Some(&push));
                    }
                }
                let sender_name = if info.source.is_from_me {
                    "You".to_string()
                } else if push.is_empty() {
                    core.display_name(&sender)
                } else {
                    push
                };
                rows.push(Row {
                    chat,
                    id: info.id.to_string(),
                    sender,
                    sender_name,
                    from_me: info.source.is_from_me,
                    ts: info.timestamp.as_secs(),
                    x,
                    raw: m.message.encode_to_vec(),
                });
            }
            if !rows.is_empty() {
                let new: Vec<NewMessage<'_>> = rows
                    .iter()
                    .map(|r| NewMessage {
                        chat_jid: &r.chat,
                        id: &r.id,
                        sender: &r.sender,
                        sender_name: &r.sender_name,
                        from_me: r.from_me,
                        ts: r.ts,
                        kind: r.x.kind,
                        text: &r.x.text,
                        raw: &r.raw,
                        quoted_id: &r.x.quoted_id,
                        quoted_text: &r.x.quoted_text,
                        quoted_sender: &r.x.quoted_sender,
                        forwarded: r.x.forwarded,
                        status: 0,
                    })
                    .collect();
                if let Err(e) = core.store.insert_messages(&new, true) {
                    log::error!("storing messages: {e}");
                }
                for r in rows {
                    if let Ok(Some(msg)) = core.store.find_message(&r.chat, &r.id) {
                        crate::api::fire_webhooks(core, &msg);
                        core.emit(AppEvent::Message(msg));
                    }
                }
                changed = true;
            }
            if changed {
                core.emit(AppEvent::ChatsChanged);
            }
        }
        Event::HistorySync(h) => {
            let h = (**h).clone();
            let c = core.clone();
            // Chunks can be several MB: decode and import off the async runtime.
            let res = tokio::task::spawn_blocking(move || import_history(&c, &h)).await;
            let (c2, cl) = (core.clone(), client.clone());
            tokio::spawn(async move { resolve_lids(&c2, &cl).await });
            match res {
                Ok(Ok(n)) => log::info!("history sync: imported {n} messages"),
                Ok(Err(e)) => log::error!("history sync import: {e}"),
                Err(e) => log::error!("history sync task: {e}"),
            }
            core.emit(AppEvent::ChatsChanged);
        }
        Event::ContactUpdate(u) => {
            CONTACT_EVENTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if u.action.full_name.as_deref().or(u.action.first_name.as_deref()).is_some_and(|n| !n.trim().is_empty()) {
                CONTACT_NAMED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            if let (Some(lid), Some(pn)) = (u.action.lid_jid.as_deref(), u.action.pn_jid.as_deref()) {
                core.learn_lids([(lid.to_string(), pn.to_string())]);
            }
            let name = u.action.full_name.clone().or_else(|| u.action.first_name.clone());
            if let Some(name) = name.filter(|n| !n.trim().is_empty()) {
                let jid = u.action.pn_jid.as_deref().filter(|p| !p.is_empty()).map(user_jid).unwrap_or_else(|| core.canon(&u.jid.to_non_ad_string()));
                let _ = core.store.upsert_contact(&jid, Some(&name), None);
                core.emit(AppEvent::ChatsChanged);
            }
        }
        Event::MarkChatAsReadUpdate(u) => {
            let jid = core.canon(&u.jid.to_non_ad_string());
            match u.action.read {
                // an old one can be replayed long after: only what it covered is read
                Some(true) => match cleared_until(u.action.message_range.as_option(), u.action_timestamp.map(|t| t.as_secs())) {
                    Some(until) => drop(core.store.read_until(&jid, until)),
                    None if !u.from_full_sync => drop(core.store.set_unread(&jid, 0)),
                    None => {}
                },
                Some(false) => drop(core.store.set_unread(&jid, -1)),
                None => {}
            }
            core.emit(AppEvent::ChatsChanged);
        }
        Event::FavoritesUpdate(u) => {
            let list: Vec<(String, String)> = u
                .action
                .favorites
                .iter()
                .filter_map(|f| f.id.clone().filter(|i| !i.is_empty()))
                .map(|id| {
                    let jid = id.parse::<Jid>().map(|j| j.to_non_ad_string()).unwrap_or_else(|_| id.clone());
                    (id, core.canon(&jid))
                })
                .collect();
            if let Err(e) = core.store.set_favorites(&list) {
                log::error!("favorites: {e}");
            }
            core.emit(AppEvent::ChatsChanged);
        }
        Event::MuteUpdate(u) => {
            let jid = core.canon(&u.jid.to_non_ad_string());
            let until = if u.action.muted != Some(true) {
                0
            } else {
                match u.action.mute_end_timestamp {
                    Some(t) if t > 0 => t / 1000,
                    _ => -1,
                }
            };
            let _ = core.store.set_muted(&jid, until);
            core.emit(AppEvent::ChatsChanged);
        }
        Event::StarUpdate(u) => {
            let chat = core.canon(&u.chat_jid.to_non_ad_string());
            let _ = core.store.set_starred(&chat, &u.message_id, u.action.starred == Some(true));
            core.emit(AppEvent::ChatsChanged);
        }
        Event::DeleteChatUpdate(u) => {
            if let Some(until) = cleared_until(u.action.message_range.as_option(), u.action_timestamp.map(|t| t.as_secs())) {
                let _ = core.store.clear_chat_until(&core.canon(&u.jid.to_non_ad_string()), until, true, false);
            }
            core.emit(AppEvent::ChatsChanged);
        }
        Event::ClearChatUpdate(u) => {
            if let Some(until) = cleared_until(u.action.message_range.as_option(), u.action_timestamp.map(|t| t.as_secs())) {
                let _ = core.store.clear_chat_until(&core.canon(&u.jid.to_non_ad_string()), until, false, !u.delete_starred);
            }
            core.emit(AppEvent::ChatsChanged);
        }
        Event::DeleteMessageForMeUpdate(u) => {
            let _ = core.store.delete_message(&core.canon(&u.chat_jid.to_non_ad_string()), &u.message_id);
            core.emit(AppEvent::ChatsChanged);
        }
        Event::ArchiveUpdate(u) => {
            let _ = core.store.upsert_chat_meta(&core.canon(&u.jid.to_non_ad_string()), None, None, None, u.action.archived, None);
            core.emit(AppEvent::ChatsChanged);
        }
        Event::PinUpdate(u) => {
            let _ = core.store.upsert_chat_meta(&core.canon(&u.jid.to_non_ad_string()), None, None, None, None, u.action.pinned);
            core.emit(AppEvent::ChatsChanged);
        }
        Event::ChatPresence(p) => {
            let typing = !matches!(p.state, whatsapp_rust::wacore::types::presence::ChatActivity::Idle);
            core.emit(AppEvent::Typing {
                chat: core.canon(&canonical_chat(&p.source)),
                who: core.person(&core.canon(&p.source.sender.to_non_ad_string())).short(),
                typing,
            });
        }
        Event::Receipt(r) => {
            use whatsapp_rust::wacore::types::presence::ReceiptType as R;
            let chat = core.canon(&canonical_chat(&r.source));
            let ids: Vec<String> = r.message_ids.iter().map(|i| i.to_string()).collect();
            let at = r.timestamp.as_secs();
            let status = match r.r#type {
                R::Delivered => 2,
                R::Read => 3,
                R::Played => 4,
                R::ReadSelf | R::PlayedSelf => {
                    // Read (or listened to) on another device of ours.
                    if matches!(r.r#type, R::PlayedSelf) {
                        let _ = core.store.set_status(&chat, &ids, 4);
                    }
                    if chat == "status@broadcast" {
                        for id in &ids {
                            let _ = core.store.mark_status_viewed(id);
                        }
                    } else if let Err(e) = core.store.read_elsewhere(&chat, &ids, at) {
                        log::error!("read on another device: {e}");
                    }
                    core.emit(AppEvent::ChatsChanged);
                    return;
                }
                _ => return,
            };
            let who = core.canon(&r.source.sender.to_non_ad_string());
            let me = client.pn().map(|j| j.to_non_ad_string()).unwrap_or_default();
            // My own other devices got it: that says nothing, except in the chat with myself.
            if (r.source.is_from_me || who == me) && chat != me {
                return;
            }
            let status = if chat == me { 3 } else { status };
            match core.store.receive(&chat, &ids, &who, status, at) {
                Ok(true) => core.emit(AppEvent::ChatsChanged),
                Ok(false) => {}
                Err(e) => log::error!("storing a receipt: {e}"),
            }
        }
        Event::Presence(p) => {
            use whatsapp_rust::wacore::types::presence::PresenceStatus;
            core.emit(AppEvent::Presence {
                jid: core.canon(&p.from.to_non_ad_string()),
                online: matches!(p.status, PresenceStatus::Available),
                last_seen: p.last_seen.map(|t| t.as_secs()).unwrap_or(0),
            });
        }
        Event::UserAboutUpdate(u) => {
            let _ = core.store.set_about(&core.canon(&u.jid.to_non_ad_string()), &u.status);
        }
        Event::PictureUpdate(u) => {
            core.wa.forget_avatar(core, &core.canon(&u.jid.to_non_ad_string()));
            core.emit(AppEvent::ChatsChanged);
        }
        Event::GroupUpdate(u) => {
            let chat = u.group_jid.to_non_ad_string();
            let (pn, own) = (u.participant_pn.as_ref().map(|j| j.to_non_ad_string()), u.participant.as_ref().map(|j| j.to_non_ad_string()));
            // it says which hidden id is whose, and what they call themselves
            let people = crate::notice::people_in(&u.action);
            let mut pairs: Vec<(String, String)> = own.clone().zip(pn.clone()).into_iter().collect();
            pairs.extend(people.iter().filter_map(|p| Some((p.lid.as_ref().unwrap_or(&p.jid).to_non_ad_string(), p.phone_number.as_ref().unwrap_or(&p.jid).to_non_ad_string()))));
            core.learn_lids(pairs);
            let actor = pn.or(own).map(|j| core.canon(&j));
            if let (Some(a), Some(n)) = (&actor, u.notify.as_deref().filter(|n| !n.trim().is_empty())) {
                let _ = core.store.upsert_contact(a, None, Some(n));
            }
            let labels: Vec<(String, String)> =
                people.iter().filter_map(|p| Some((core.canon(&p.phone_number.as_ref().unwrap_or(&p.jid).to_non_ad_string()), p.display_name.clone()?))).collect();
            if !labels.is_empty() {
                let _ = core.store.learn_push_names(labels.iter().map(|(j, n)| (j.as_str(), n.as_str())));
            }
            if let Some(text) = crate::notice::of_group(core, actor.as_deref(), &u.action) {
                let id = format!("sys-{}-{}", u.notification_id.clone().unwrap_or_else(|| u.timestamp.as_secs().to_string()), u.action_index);
                let _ = core.store.insert_system(&chat, &id, u.timestamp.as_secs(), &text);
                use whatsapp_rust::wacore::stanza::groups::GroupNotificationAction as A;
                match &*u.action {
                    A::Subject { subject, .. } => drop(core.store.upsert_chat_meta(&chat, Some(subject), None, None, None, None)),
                    A::Add { participants, .. } => core.store.bump_members(&chat, participants.len() as i64),
                    A::Remove { participants, .. } => core.store.bump_members(&chat, -(participants.len() as i64)),
                    _ => {}
                }
                core.emit(AppEvent::ChatsChanged);
            }
        }
        Event::IncomingCall(c) => {
            crate::calls::on_signal(core, c);
            use whatsapp_rust::wacore::types::call::CallAction;
            let CallAction::Offer { call_id, call_creator, is_video, group_jid, .. } = &c.action else { return };
            if c.offline || c.call_ended || core.store.call(call_id).is_some() {
                return;
            }
            // A group's call belongs to the group; otherwise to whoever called.
            let from = if c.group.is_some() { call_creator } else { &c.from };
            let jid = group_jid.as_ref().map(|g| g.to_non_ad_string()).unwrap_or_else(|| core.canon(&from.to_non_ad_string()));
            let call = crate::store::Call {
                id: call_id.clone(),
                jid,
                name: String::new(),
                ts: chrono::Utc::now().timestamp(),
                missed: false,
                video: *is_video,
                from_me: false,
                secs: 0,
            };
            let _ = core.store.add_call(&call);
            core.emit(AppEvent::ChatsChanged);
        }
        Event::CallEndedElsewhere(c) => crate::calls::on_elsewhere(core, &c.call_id),
        // like WhatsApp: a notice in the chat when someone's security code changes
        // (they reinstalled or moved phones); only in chats that already exist
        Event::IdentityChange(c) => {
            let jid = core.canon(&c.user.to_non_ad_string());
            if core.store.has_chat(&jid) && core.cfg().security_notices {
                let ts = chrono::Utc::now().timestamp();
                let text = format!("🔒 Your security code with {} changed.", crate::notice::mark(&jid));
                let _ = core.store.insert_system(&jid, &format!("idchg-{ts}"), ts, &text);
                core.emit(AppEvent::ChatsChanged);
            }
        }
        // calls made or taken on the phone: they only fill the Calls tab
        Event::CallLogSync(c) => {
            crate::admin::log_phone_call(core, &c.record, &c.call_id, &c.call_creator_jid.to_non_ad_string(), c.from_me);
            core.emit(AppEvent::ChatsChanged);
        }
        Event::CallLogHistory(c) => {
            let creator = c.call_creator_jid.as_ref().map(|j| j.to_non_ad_string()).unwrap_or_default();
            if let (Some(id), Some(from_me)) = (&c.record.call_id, c.from_me) {
                crate::admin::log_phone_call(core, &c.record, id, &creator, from_me);
            }
            core.emit(AppEvent::ChatsChanged);
        }
        Event::MissedCall(c) => {
            // the ring told us which chat it belongs to and whether it was video
            let (jid, video) = core.store.call(&c.call_id).unwrap_or_else(|| (core.canon(&c.from.to_non_ad_string()), false));
            if jid.ends_with("@call") {
                return;
            }
            let ts = c.timestamp.as_secs();
            let call = crate::store::Call { id: c.call_id.clone(), jid: jid.clone(), name: String::new(), ts, missed: true, video, from_me: false, secs: 0 };
            let _ = core.store.add_call(&call);
            let text = if video { "📹 Missed video call" } else { "📞 Missed voice call" };
            let _ = core.store.insert_system(&jid, &format!("call-{}", c.call_id), ts, text);
            core.emit(AppEvent::ChatsChanged);
        }
        Event::DisappearingModeChanged(d) => {
            let s = format!("{d:?}");
            if let Some(jid) = s.split("jid: ").nth(1).and_then(|r| r.split(['"', ',', ' ']).find(|t| t.contains('@'))) {
                let secs = s.split("duration: ").nth(1).and_then(|r| r.split(|c: char| !c.is_ascii_digit()).next()).and_then(|n| n.parse::<i64>().ok());
                if let Some(secs) = secs {
                    let _ = core.store.set_chat_flag(&core.canon(jid), "ephemeral", secs);
                    core.emit(AppEvent::ChatsChanged);
                }
            }
        }
        _ => {}
    }
}

/// Prefer phone-number JIDs over LIDs for 1:1 chats so the same person never
/// shows up as two chats.
fn canonical_chat(src: &whatsapp_rust::wacore::types::message::MessageSource) -> String {
    if !src.is_group && src.chat.is_lid() {
        let alt = if src.is_from_me { src.recipient_alt.as_ref() } else { src.sender_alt.as_ref() };
        if let Some(pn) = alt.filter(|j| j.is_pn()) {
            return pn.to_non_ad_string();
        }
    }
    src.chat.to_non_ad_string()
}

/// Messages carry both identities of their sender/recipient: remember the pair.
fn learn_from_source(core: &Core, src: &whatsapp_rust::wacore::types::message::MessageSource) {
    let mut pairs = Vec::new();
    if src.sender.is_lid() {
        if let Some(pn) = src.sender_alt.as_ref().filter(|j| j.is_pn()) {
            pairs.push((src.sender.to_non_ad_string(), pn.to_non_ad_string()));
        }
    }
    if !src.is_group && src.chat.is_lid() {
        let alt = if src.is_from_me { src.recipient_alt.as_ref() } else { src.sender_alt.as_ref() };
        if let Some(pn) = alt.filter(|j| j.is_pn()) {
            pairs.push((src.chat.to_non_ad_string(), pn.to_non_ad_string()));
        }
    }
    if !pairs.is_empty() {
        core.learn_lids(pairs);
    }
}

/// Saved address-book names, mutes, pins, archives and stars all arrive
/// through WhatsApp's app-state collections. Replay every collection once
/// (and on demand from Settings) so nothing missed at link time stays missing.
static CONTACT_EVENTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static CONTACT_NAMED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

async fn sync_app_state(core: &Core, client: &Client, force: bool) {
    use whatsapp_rust::WAPatchName;
    let flag = core.data_dir.join("appstate_synced_v2");
    // Added later: the phone's call log lives in one collection, replayed once.
    let calls_flag = core.data_dir.join("phone_calls_synced");
    if flag.exists() && !force {
        if !calls_flag.exists() {
            match client.resync_app_state_collection(WAPatchName::Regular).await {
                Ok(r) if r.synced.contains(&WAPatchName::Regular) => drop(std::fs::write(&calls_flag, b"ok")),
                Ok(_) => log::warn!("phone call log: not synced yet, will try again"),
                Err(e) => log::warn!("phone call log: {e}"),
            }
            core.emit(AppEvent::ChatsChanged);
        }
        if !core.data_dir.join(FAVORITES_SYNCED).exists() {
            read_favorites(core, client).await;
        }
        return;
    }
    let before = core.store.named_contacts().unwrap_or(0);
    let mut all_ok = true;
    for name in [
        WAPatchName::CriticalBlock,
        WAPatchName::CriticalUnblockLow,
        WAPatchName::RegularHigh,
        WAPatchName::Regular,
        WAPatchName::RegularLow,
    ] {
        let ev0 = CONTACT_EVENTS.load(std::sync::atomic::Ordering::Relaxed);
        let named0 = CONTACT_NAMED.load(std::sync::atomic::Ordering::Relaxed);
        match client.resync_app_state_collection(name).await {
            Ok(report) => {
                let ev = CONTACT_EVENTS.load(std::sync::atomic::Ordering::Relaxed) - ev0;
                let named = CONTACT_NAMED.load(std::sync::atomic::Ordering::Relaxed) - named0;
                log::info!("app state {name:?}: synced={} ; {ev} contact events ({named} named)", report.synced.contains(&name));
                all_ok &= report.synced.contains(&name);
            }
            Err(e) => {
                log::warn!("app state {name:?}: {e}");
                all_ok = false;
            }
        }
    }
    let after = core.store.named_contacts().unwrap_or(0);
    log::info!("contacts: saved names {before} -> {after}");
    if all_ok {
        let _ = std::fs::write(&flag, b"ok");
        let _ = std::fs::write(&calls_flag, b"ok");
        let _ = std::fs::write(core.data_dir.join(FAVORITES_SYNCED), b"ok");
    }
    core.emit(AppEvent::ChatsChanged);
}

/// `9725…` or `9725…@s.whatsapp.net` -> `9725…@s.whatsapp.net`.
fn user_jid(s: &str) -> String {
    if s.contains('@') { s.to_string() } else { format!("{s}@s.whatsapp.net") }
}

/// Ask the WhatsApp session (which learns mappings from the server) for every
/// hidden ID we still hold, and fold the ones it knows into phone identities.
async fn resolve_lids(core: &Core, client: &Client) {
    static RUNNING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let Ok(_guard) = RUNNING.try_lock() else { return };
    let lids = match core.store.unresolved_lids() {
        Ok(l) => l,
        Err(e) => return log::warn!("listing hidden IDs: {e}"),
    };
    let mut pairs = Vec::new();
    for lid in &lids {
        let Ok(jid) = lid.parse::<Jid>() else { continue };
        if let Ok(Some(entry)) = client.get_lid_pn_entry(&jid).await {
            pairs.push((format!("{}@lid", entry.lid), format!("{}@s.whatsapp.net", entry.phone_number)));
        }
    }
    let n = core.learn_lids(pairs);
    log::info!("contacts: resolved {n} of {} hidden IDs to phone numbers", lids.len());
}

async fn sync_group_names(core: &Core, client: &Client) {
    match client.groups().list_participating().await {
        Ok(groups) => {
            for g in groups {
                if let Some(subject) = g.subject.as_deref() {
                    let _ = core.store.upsert_chat_meta(&g.id.to_non_ad_string(), Some(subject), None, None, None, None);
                }
            }
            core.emit(AppEvent::ChatsChanged);
        }
        Err(e) => log::warn!("fetching groups: {e}"),
    }
    learn_group_sizes(core, client).await;
}

/// A group message has two ticks when everyone got it, so Kestrel must know how many "everyone"
/// is. The list of groups comes without sizes: ask for the groups we write in, in one request.
async fn learn_group_sizes(core: &Core, client: &Client) {
    use whatsapp_rust::GroupMetadataResult as R;
    let jids: Vec<Jid> = core.store.groups_i_write_in().unwrap_or_default().iter().filter_map(|j| j.parse().ok()).collect();
    let found = match client.groups().fetch_metadata_batch(&jids).await {
        Ok(v) => v,
        Err(e) => return log::warn!("fetching group sizes: {e}"),
    };
    let (mut known, mut raised) = (0, 0);
    for g in found {
        let (id, n) = match g {
            R::Found(m) => {
                core.learn_lids(m.participants.iter().filter_map(|p| Some((p.jid.to_non_ad_string(), p.phone_number.as_ref()?.to_non_ad_string()))));
                (m.id.clone(), (m.participant_count.unwrap_or(0) as usize).max(m.participants.len()))
            }
            R::Truncated { id, participant_count } => (id, participant_count as usize),
            _ => continue,
        };
        known += 1;
        raised += core.store.set_members(&id.to_non_ad_string(), n as i64).unwrap_or(false) as u32;
    }
    log::info!("group sizes: {known} of {} groups, ticks changed in {raised}", jids.len());
    core.emit(AppEvent::ChatsChanged);
}

fn import_history(core: &Core, h: &whatsapp_rust::wacore::types::events::LazyHistorySync) -> Result<usize> {
    let hs = h.get().ok_or_else(|| anyhow!("could not decode history sync payload"))?;

    // Learn hidden-ID <-> phone pairs first so everything below lands on one identity.
    let mut pairs: Vec<(String, String)> = hs
        .phone_number_to_lid_mappings
        .iter()
        .filter_map(|m| Some((m.lid_jid.clone()?, m.pn_jid.clone()?)))
        .collect();
    for conv in &hs.conversations {
        let lid = conv.lid_jid.clone().or_else(|| conv.id.ends_with("@lid").then(|| conv.id.clone()));
        let pn = conv.pn_jid.clone().or_else(|| conv.id.ends_with("@s.whatsapp.net").then(|| conv.id.clone()));
        if let (Some(l), Some(p)) = (lid, pn) {
            pairs.push((l, p));
        }
    }
    core.learn_lids(pairs);

    for p in &hs.pushnames {
        if let (Some(id), Some(name)) = (p.id.as_deref(), p.pushname.as_deref()) {
            let _ = core.store.upsert_contact(&core.canon(id), None, Some(name));
        }
    }

    // Asked for (older messages, or ticks): the chat's own details in there are not news.
    let asked = hs.sync_type == wa::history_sync::HistorySyncType::ON_DEMAND;
    let mut total = 0;
    for conv in &hs.conversations {
        let mut chat_jid = core.canon(&conv.id);
        if chat_jid.ends_with("@lid") {
            if let Some(pn) = conv.pn_jid.as_deref().filter(|s| !s.is_empty()) {
                chat_jid = pn.to_string();
            }
        }
        if chat_jid.ends_with("@broadcast") || chat_jid.is_empty() {
            continue;
        }
        let name = conv.name.as_deref().or(conv.display_name.as_deref()).filter(|s| !s.is_empty());
        let ts = conv.conversation_timestamp.or(conv.last_msg_timestamp).map(|t| t as i64);
        core.store.upsert_chat_meta(
            &chat_jid,
            name,
            ts,
            conv.unread_count.map(i64::from).filter(|_| !asked),
            conv.archived.filter(|_| !asked),
            conv.pinned.map(|p| p > 0).filter(|_| !asked),
        )?;

        let is_group = chat_jid.ends_with("@g.us");
        let mut rows = Vec::with_capacity(conv.messages.len());
        let mut receipts = Vec::new();
        for hm in &conv.messages {
            let Some(wmi) = hm.message.as_option() else { continue };
            let Some(msg) = wmi.message.as_option() else { continue };
            let key = &wmi.key;
            let from_me = key.from_me.unwrap_or(false);
            let Some(id) = key.id.clone() else { continue };
            let sender = if from_me {
                String::new()
            } else if is_group {
                core.canon(&key.participant.clone().or_else(|| wmi.participant.clone()).unwrap_or_default())
            } else {
                chat_jid.clone()
            };
            let sender_name = if from_me {
                "You".to_string()
            } else {
                wmi.push_name.clone().filter(|s| !s.is_empty()).or_else(|| core.store.contact_name(&sender)).unwrap_or_default()
            };
            let ts = wmi.message_timestamp.unwrap_or(0) as i64;
            if apply_protocol(core, &chat_jid, &sender, from_me, msg) {
                continue;
            }
            let Some(x) = extract(msg) else { continue };
            if from_me {
                for r in &wmi.user_receipt {
                    let (status, at) = match (r.played_timestamp.unwrap_or(0), r.read_timestamp.unwrap_or(0), r.receipt_timestamp.unwrap_or(0)) {
                        (p, _, _) if p > 0 => (4, p),
                        (_, r, _) if r > 0 => (3, r),
                        (_, _, d) if d > 0 => (2, d),
                        _ => continue,
                    };
                    let who = r.user_jid.parse::<Jid>().map(|j| j.to_non_ad_string()).unwrap_or_else(|_| r.user_jid.clone());
                    receipts.push((id.clone(), core.canon(&who), status, at));
                }
            }
            rows.push((id, sender, sender_name, from_me, ts, x, msg.encode_to_vec(), tick_of(wmi.status)));
        }
        core.store.add_receipts(&chat_jid, &receipts)?;
        let new: Vec<NewMessage<'_>> = rows
            .iter()
            .map(|r| NewMessage {
                chat_jid: &chat_jid,
                id: &r.0,
                sender: &r.1,
                sender_name: &r.2,
                from_me: r.3,
                ts: r.4,
                kind: r.5.kind,
                text: &r.5.text,
                raw: &r.6,
                quoted_id: &r.5.quoted_id,
                quoted_text: &r.5.quoted_text,
                quoted_sender: &r.5.quoted_sender,
                forwarded: r.5.forwarded,
                status: r.7,
            })
            .collect();
        total += core.store.insert_messages(&new, false)?;
        // what people call themselves, for those who only wrote before Kestrel was here
        let _ = core.store.learn_push_names(rows.iter().filter(|r| !r.3 && r.2.chars().any(|c| !c.is_ascii_digit())).map(|r| (r.1.as_str(), r.2.as_str())));
    }
    Ok(total)
}

/// How far the phone says a message got, as `Message::status`.
fn tick_of(s: Option<wa::web_message_info::Status>) -> i64 {
    use wa::web_message_info::Status as S;
    match s {
        Some(S::SERVER_ACK) => 1,
        Some(S::DELIVERY_ACK) => 2,
        Some(S::READ) => 3,
        Some(S::PLAYED) => 4,
        _ => 0,
    }
}

/// A visible message's display data, plus reply/forward context.
pub struct Extracted {
    pub kind: &'static str,
    pub text: String,
    pub quoted_id: String,
    pub quoted_text: String,
    pub quoted_sender: String,
    pub forwarded: bool,
}

pub fn extract(msg: &wa::Message) -> Option<Extracted> {
    let (kind, text) = summarize(msg)?;
    let base = msg.get_base_message();
    let ctx = [
        base.extended_text_message.as_option().and_then(|m| m.context_info.as_option()),
        base.image_message.as_option().and_then(|m| m.context_info.as_option()),
        base.video_message.as_option().and_then(|m| m.context_info.as_option()),
        base.audio_message.as_option().and_then(|m| m.context_info.as_option()),
        base.document_message.as_option().and_then(|m| m.context_info.as_option()),
        base.sticker_message.as_option().and_then(|m| m.context_info.as_option()),
        crate::boxes::answer_context(msg),
    ]
    .into_iter()
    .flatten()
    .next();
    let mut x = Extracted { kind, text, quoted_id: String::new(), quoted_text: String::new(), quoted_sender: String::new(), forwarded: false };
    if let Some(c) = ctx {
        x.forwarded = c.is_forwarded == Some(true);
        if let (Some(id), Some(q)) = (c.stanza_id.clone(), c.quoted_message.as_option()) {
            x.quoted_id = id;
            x.quoted_text = summarize(q).map(|(_, t)| t).unwrap_or_default();
            x.quoted_sender = c.participant.clone().unwrap_or_default();
        }
    }
    Some(x)
}

/// Reactions, edits and deletions change an existing message instead of adding one.
/// Returns true when `msg` was one of those.
fn apply_protocol(core: &Core, chat: &str, sender: &str, from_me: bool, msg: &wa::Message) -> bool {
    use whatsapp_rust::waproto::whatsapp::message::protocol_message::Type;
    let base = msg.get_base_message();
    if let Some(r) = base.reaction_message.as_option() {
        if let Some(id) = r.key.as_option().and_then(|k| k.id.clone()) {
            let who = if from_me { "me" } else { sender };
            let _ = core.store.set_reaction(chat, &id, who, r.text.as_deref().unwrap_or(""));
        }
        return true;
    }
    if let Some(p) = base.protocol_message.as_option() {
        let id = p.key.as_option().and_then(|k| k.id.clone());
        match (p.r#type, id) {
            (Some(t), Some(id)) if t == Type::REVOKE => {
                let _ = core.store.set_deleted(chat, &id);
            }
            // someone set (or cleared) their tag in a group
            (Some(t), _) if t == Type::GROUP_MEMBER_LABEL_CHANGE => {
                let label = p.member_label.as_option().and_then(|l| l.label.clone()).unwrap_or_default();
                let who = if from_me { core.wa.me().unwrap_or_default() } else { sender.to_string() };
                let _ = core.store.set_member_label(chat, &who, &label);
            }
            (Some(t), Some(id)) if t == Type::MESSAGE_EDIT => {
                if let Some(text) = p.edited_message.as_option().and_then(|e| summarize(e)).map(|(_, t)| t) {
                    let _ = core.store.set_edited(chat, &id, &text);
                }
            }
            _ => {}
        }
        return true;
    }
    false
}

/// Turn a protocol message into (kind, display text). `None` for protocol
/// plumbing (receipts, key distribution, edits, reactions...) that is not a
/// visible chat message.
fn summarize(msg: &wa::Message) -> Option<(&'static str, String)> {
    let base = msg.get_base_message();
    if let Some(t) = base.text_content() {
        return Some(("text", t.to_string()));
    }
    let caption = base.get_caption().map(|c| format!(" {c}")).unwrap_or_default();
    if base.image_message.as_option().is_some() {
        return Some(("image", format!("📷 Photo{caption}")));
    }
    if base.video_message.as_option().is_some() {
        return Some(("video", format!("🎥 Video{caption}")));
    }
    if let Some(a) = base.audio_message.as_option() {
        let secs = a.seconds.unwrap_or(0);
        let label = if a.ptt.unwrap_or(false) { "🎤 Voice message" } else { "🎵 Audio" };
        return Some(("audio", format!("{label} ({}:{:02})", secs / 60, secs % 60)));
    }
    if let Some(d) = base.document_message.as_option() {
        let name = d.file_name.clone().or_else(|| d.title.clone()).unwrap_or_else(|| "file".into());
        return Some(("document", format!("📄 {name}{caption}")));
    }
    if base.sticker_message.as_option().is_some() {
        return Some(("sticker", "🧩 Sticker".into()));
    }
    if let Some(l) = base.location_message.as_option() {
        let name = l.name.clone().unwrap_or_default();
        return Some((
            "location",
            format!("📍 {} ({:.5}, {:.5})", name, l.degrees_latitude.unwrap_or(0.0), l.degrees_longitude.unwrap_or(0.0)),
        ));
    }
    if let Some(c) = base.contact_message.as_option() {
        return Some(("contact", format!("👤 {}", c.display_name.clone().unwrap_or_default())));
    }
    if let Some(e) = base.event_message.as_option() {
        return Some(("event", format!("📅 {}", e.name.clone().unwrap_or_default())));
    }
    for poll in [base.poll_creation_message.as_option(), base.poll_creation_message_v2.as_option(), base.poll_creation_message_v3.as_option()].into_iter().flatten() {
        let opts: Vec<String> = poll.options.iter().filter_map(|o| o.option_name.clone()).collect();
        return Some(("poll", format!("📊 {} [{}]", poll.name.clone().unwrap_or_default(), opts.join(" / "))));
    }
    if let Some(c) = base.contacts_array_message.as_option() {
        let names: Vec<String> = c.contacts.iter().filter_map(|x| x.display_name.clone()).collect();
        return Some(("contact", format!("👤 {}", names.join(", "))));
    }
    if let Some(g) = base.group_invite_message.as_option() {
        return Some(("text", format!("👥 {}{}", g.group_name.clone().unwrap_or_default(), g.caption.clone().map(|c| format!("\n{c}")).unwrap_or_default())));
    }
    crate::boxes::summary(msg)
}

#[cfg(test)]
mod tests {
    /// An answer goes to the chat it was written in. "Reply privately" once posted in the group.
    #[test]
    fn answers_go_where_they_were_written() {
        use super::wa;
        use crate::core::{Actor, Core};
        use whatsapp_rust::proto_helpers::MessageExt as _;
        let dir = std::env::temp_dir().join(format!("kestrel-answers-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let core = Core::new(dir.clone(), rt.handle().clone()).unwrap();
        let (group, dana) = ("120363000000009@g.us", "972500000001@s.whatsapp.net");
        let row = crate::store::NewMessage { chat_jid: group, id: "Q1", sender: dana, sender_name: "Dana", from_me: false, ts: 1_760_000_000, kind: "text", text: "who's coming?", raw: &[], quoted_id: "", quoted_text: "", quoted_sender: "", forwarded: false, status: 0 };
        core.store.insert_messages(&[row], false).unwrap();
        let q = core.message(group, "Q1").unwrap();
        rt.block_on(async {
            core.answer(dana, &q, "only between us", &[]).await.unwrap();
            core.answer(group, &q, "me and @972500000001", &[dana.to_string()]).await.unwrap();
            core.send_text_reply(Actor::Human, group, "an agent's way", Some("Q1")).await.unwrap();
        });
        let sent = core.wa.outbox.lock().unwrap().clone();
        let ctx = |m: &wa::Message| m.extended_text_message.as_option().and_then(|t| t.context_info.as_option()).cloned().unwrap();
        assert_eq!(sent.iter().map(|(to, _)| to.as_str()).collect::<Vec<_>>(), [dana, group, group]);
        assert!(sent.iter().all(|(_, m)| ctx(m).stanza_id.as_deref() == Some("Q1") && ctx(m).participant.as_deref() == Some(dana)));
        // the private one says which chat the quoted message is from; an answer keeps its mentions
        assert_eq!(ctx(&sent[0].1).remote_jid.as_deref(), Some(group));
        assert_eq!(ctx(&sent[1].1).remote_jid, None);
        assert_eq!(ctx(&sent[1].1).mentioned_jid, [dana]);
        // voice messages, photos, videos, files and stickers can carry an answer too
        let mut kinds = vec![wa::Message::default(); 5];
        kinds[0].audio_message = super::MessageField::some(Default::default());
        kinds[1].image_message = super::MessageField::some(Default::default());
        kinds[2].video_message = super::MessageField::some(Default::default());
        kinds[3].document_message = super::MessageField::some(Default::default());
        kinds[4].sticker_message = super::MessageField::some(Default::default());
        for m in &mut kinds {
            assert!(m.set_context_info(core.wa.quote_context(&q, group).unwrap()));
        }
        drop(core);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn favorites_are_written_the_way_the_phone_has_them() {
        use super::with_favorite;
        let f = |a: &str, b: &str| (a.to_string(), b.to_string());
        let (dana, me) = ("1@s.whatsapp.net", "5@lid".to_string());
        // a list of plain numbers stays one
        let v = with_favorite(vec![f("3@g.us", "3@g.us")], dana, true, Some(me.clone()));
        assert_eq!(v, [f("3@g.us", "3@g.us"), f(dana, dana)]);
        // one that hides numbers gets the hidden id
        let v = with_favorite(vec![f("7@lid", "2@s.whatsapp.net")], dana, true, Some(me));
        assert_eq!(v[1], f("5@lid", dana));
        // twice is once, and out again
        let v = with_favorite(v, dana, true, None);
        assert_eq!(v.len(), 2);
        assert_eq!(with_favorite(v, dana, false, None), [f("7@lid", "2@s.whatsapp.net")]);
    }

    #[test]
    fn clears_reach_only_what_they_covered() {
        use super::{cleared_until, wa};
        let mut r = wa::sync_action_value::SyncActionMessageRange::default();
        r.last_message_timestamp = Some(1_760_000_000);
        assert_eq!(cleared_until(Some(&r), Some(1_770_000_000)), Some(1_760_000_000));
        assert_eq!(cleared_until(None, Some(1_770_000_000)), Some(1_770_000_000));
        // the sync doesn't say when: nothing may be deleted
        assert_eq!(cleared_until(None, None), None);
        assert_eq!(cleared_until(None, Some(0)), None);
    }

    #[test]
    fn a_photo_becomes_a_512_webp_sticker() {
        // a wide noisy photo (hard to compress) must still fit WhatsApp's sticker size
        let mut img = image::RgbImage::new(1600, 900);
        let mut seed = 7u32;
        for p in img.pixels_mut() {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            *p = image::Rgb([(seed >> 16) as u8, (seed >> 8) as u8, seed as u8]);
        }
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let webp = super::sticker_webp(&png).unwrap();
        assert_eq!(&webp[0..4], b"RIFF");
        assert_eq!(&webp[8..12], b"WEBP");
        assert!(webp.len() <= 100 * 1024, "{} bytes", webp.len());
        let back = image::load_from_memory_with_format(&webp, image::ImageFormat::WebP).unwrap().to_rgba8();
        assert_eq!((back.width(), back.height()), (512, 512));
        // fitted, not stretched: the top and bottom bands stay transparent
        assert_eq!(back.get_pixel(256, 5)[3], 0);
        assert!(back.get_pixel(256, 256)[3] > 200);
    }
}
