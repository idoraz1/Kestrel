//! The agent toolbox: everything an AI agent can do with the user's WhatsApp,
//! defined once and served two ways: MCP (`tools/list`, `tools/call`) and
//! REST (`GET /api/tools`, `POST /api/tools/{name}` with the arguments as JSON).
//!
//! Policy (set by the user under Agents & MCP):
//! - reading never needs permission;
//! - read only: nothing that changes anything;
//! - approve sends: text messages wait for the user's approval; other things
//!   people would see (files, polls, statuses…) and hard-to-undo actions are refused;
//! - full control: everything, within the per-minute send limit.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};

use crate::core::{Actor, AppEvent, Core};
use crate::desk::{BoxMsg, BoxStyle};
use crate::wa::ChatAction;

const FLOW_HELP: &str = "Save a flow. It is always saved turned off, for the user (or set_flow) to turn on. \
Format: {name, trigger, scope: 'private'|'all'|'chats', chats: [jid], again_hours, stop_on_me, steps: [block]}. \
trigger: {on:'any'} | {on:'keywords',words:[]} | {on:'first',days} | {on:'missed_call'} | {on:'manual'}. \
Every block is {do: …} plus its fields (id is given by itself; set ids only to jump to them): \
message{text}; menu{title,body,footer,style:'poll'|'numbers'|'buttons',ways:[{text,steps}],again,other:[block],save}; \
ask{question,save,check:'text'|'number'|'email'|'phone'|'date'|'yes_no',again}; file{path,caption}; \
if{cases:[{test,steps}],other:[block]} with test {if:'says',words} | {if:'answer',name,op:'is'|'not'|'has'|'more'|'less'|'filled'|'empty',value} | {if:'saved'} | {if:'stage',stage} | {if:'in_list',list} | {if:'away'}; \
hours{from,to,days:[0=Sunday…],open:[block],closed:[block]}; wait{minutes,stop_if_reply}; claude{instructions,turns,person:[block]}; \
note{text}; stage{stage}; list{list,remove}; set{name,value}; remind{minutes,text,unless_reply}; notify{text}; react{emoji}; read; \
http{url,body,save,part}; jump{to}; run_flow{flow}; hand_over{text}; stop. \
Texts may use {name}, {greeting}, {date}, {time}, {message} (their last message) and every saved answer as {its name}. \
After a branch ends, the flow goes on with the block below it. Returns the id and anything still missing.";

/// Tool descriptions, in MCP's format (name, description, inputSchema, annotations).
pub fn definitions() -> Value {
    let chat = json!({"type": "string", "description": "Chat: a JID (15551234567@s.whatsapp.net, 1203…@g.us), a phone number, or a chat/contact name"});
    let msg_id = json!({"type": "string", "description": "Message id (the 'id' field of a message)"});
    let list_of = |what: &str| json!({"type": "array", "items": {"type": "string"}, "description": what});
    let read = json!({"readOnlyHint": true});
    let act = json!({"readOnlyHint": false, "destructiveHint": false});
    let risky = json!({"readOnlyHint": false, "destructiveHint": true});
    let t = |name: &str, desc: &str, props: Value, required: &[&str], ann: &Value| {
        json!({
            "name": name,
            "description": desc,
            "inputSchema": {"type": "object", "properties": props, "required": required},
            "annotations": ann,
        })
    };
    json!([
        // ------------------------------------------------ reading
        t("whatsapp_status", "Connection state, the user's own number and name, agent permission mode, and counts of chats, messages and unread.", json!({}), &[], &read),
        t("list_chats", "List chats, pinned first then most recent, with last message preview, unread count, muted/archived/pinned flags.", json!({
            "query": {"type": "string", "description": "Filter by chat name, number or JID"},
            "unread_only": {"type": "boolean"},
            "groups_only": {"type": "boolean"},
            "archived": {"type": "boolean", "description": "true: only archived chats; false: only not archived; omit: both"},
            "limit": {"type": "integer", "default": 30}
        }), &[], &read),
        t("read_messages", "Read messages from one chat, oldest first. Page back with before_ts = the ts of the oldest message you have.", json!({
            "chat": chat, "limit": {"type": "integer", "default": 40}, "before_ts": {"type": "integer"}
        }), &["chat"], &read),
        t("get_message", "One message with the message it replies to, its delivery/read receipts, and poll votes if it is a poll.", json!({
            "chat": chat, "message_id": msg_id
        }), &["chat", "message_id"], &read),
        t("unread_digest", "Every chat with unread messages, with those messages. Ideal for 'what did I miss?'.", json!({
            "max_chats": {"type": "integer", "default": 20}, "max_messages_per_chat": {"type": "integer", "default": 20}
        }), &[], &read),
        t("search_messages", "Full-text search across all messages (prefix match per word), newest first.", json!({
            "query": {"type": "string"}, "chat": chat, "limit": {"type": "integer", "default": 30}
        }), &["query"], &read),
        t("find_contacts", "Find contacts by name or number. Returns JIDs usable as 'to' or 'chat'.", json!({
            "query": {"type": "string"}, "limit": {"type": "integer", "default": 20}
        }), &["query"], &read),
        t("chat_info", "Details of a chat. Groups: subject, description, members with admin roles, settings. People: saved name, about text.", json!({
            "chat": chat
        }), &["chat"], &read),
        t("groups_in_common", "Groups the user shares with a person.", json!({"chat": chat}), &["chat"], &read),
        t("check_number", "Is this phone number on WhatsApp? Returns its JID if so.", json!({
            "phone": {"type": "string", "description": "Phone number with country code"}
        }), &["phone"], &read),
        t("list_starred", "Starred messages, newest first.", json!({"limit": {"type": "integer", "default": 50}}), &[], &read),
        t("list_calls", "Call history: who, when, missed or not, voice or video.", json!({"limit": {"type": "integer", "default": 50}}), &[], &read),
        t("list_status_updates", "Status updates from the last 24 hours (text, captions, who posted them).", json!({}), &[], &read),
        t("list_channels", "Channels the user follows.", json!({}), &[], &read),
        t("read_channel", "Latest updates of a channel, with reaction counts. Each update's 'id' is its post id.", json!({
            "channel": {"type": "string", "description": "Channel JID (…@newsletter)"}
        }), &["channel"], &read),
        t("list_communities", "Communities the user is in, with their groups.", json!({}), &[], &read),
        t("community_members", "Everyone in a community's groups.", json!({
            "community": {"type": "string", "description": "Community JID (…@g.us) from list_communities"}
        }), &["community"], &read),
        t("list_lists", "The user's chat lists (like Work or Family) and the chats in each.", json!({}), &[], &read),
        t("list_scheduled", "Messages scheduled to be sent later.", json!({}), &[], &read),
        t("download_media", "Download a message's photo, video, voice note, sticker or document. Returns the local file path.", json!({
            "chat": chat, "message_id": msg_id,
            "sound": {"type": "boolean", "default": false, "description": "For a sticker with sound: the sound instead of the picture"}
        }), &["chat", "message_id"], &read),
        t("get_older_messages", "Ask the user's phone for 50 messages from before message_id, or from before the oldest one Kestrel has. For messages already here it brings back a photo or file that can't be downloaded. They arrive some seconds later if the phone is online; then use read_messages.", json!({
            "chat": chat, "message_id": msg_id
        }), &["chat"], &read),
        t("wait_for_messages", "Wait until new incoming messages arrive (or timeout), then return them. Use to build reactive agents and auto-responders.", json!({
            "chat": chat,
            "timeout_seconds": {"type": "integer", "default": 60, "maximum": 300},
            "since_ts": {"type": "integer", "description": "Also return stored messages newer than this"}
        }), &[], &read),
        // ------------------------------------------------ sending
        t("send_message", "Send a text message as the user, optionally as a reply or with @mentions. In 'approve sends' mode it waits for the user's approval.", json!({
            "to": chat, "text": {"type": "string"},
            "reply_to": {"type": "string", "description": "Message id in that chat to reply to"},
            "mentions": list_of("People to @mention in a group (JIDs or numbers); write @<number> in the text where each goes")
        }), &["to", "text"], &act),
        t("send_file", "Send a photo, video, audio or document. Give a local path, an http(s) URL, or base64 data with a file name.", json!({
            "to": chat,
            "path": {"type": "string"}, "url": {"type": "string"},
            "base64": {"type": "string"}, "filename": {"type": "string"},
            "caption": {"type": "string"},
            "hd": {"type": "boolean", "description": "Photos in HD quality"},
            "as_sticker": {"type": "boolean", "description": "Send a photo as a sticker (made into a 512x512 WebP; no caption)"},
            "reply_to": {"type": "string", "description": "Message id in that chat to reply to"}
        }), &["to"], &act),
        t("send_poll", "Send a poll.", json!({
            "to": chat, "question": {"type": "string"}, "options": list_of("2 to 12 options"),
            "multiple": {"type": "boolean", "description": "Allow more than one answer"}
        }), &["to", "question", "options"], &act),
        t("send_location", "Send a location pin.", json!({
            "to": chat, "latitude": {"type": "number"}, "longitude": {"type": "number"}, "name": {"type": "string"}
        }), &["to", "latitude", "longitude"], &act),
        t("send_contact", "Share a contact card.", json!({
            "to": chat, "contact": {"type": "string", "description": "The contact to share: JID, number or name"}
        }), &["to", "contact"], &act),
        t("send_event", "Create an event in a chat.", json!({
            "to": chat, "name": {"type": "string"}, "description": {"type": "string"},
            "start_ts": {"type": "integer", "description": "Unix seconds"},
            "end_ts": {"type": "integer", "description": "Optional end, Unix seconds"},
            "place": {"type": "string", "description": "Optional location, free text"},
            "call_link": {"type": "string", "enum": ["voice", "video"], "description": "Add a WhatsApp call link to the event"}
        }), &["to", "name", "start_ts"], &act),
        t("forward", "Forward a message to one or more chats.", json!({
            "chat": chat, "message_id": msg_id, "to": list_of("Chats to forward to")
        }), &["chat", "message_id", "to"], &act),
        t("react", "React to a message with an emoji (empty string removes the reaction).", json!({
            "chat": chat, "message_id": msg_id, "emoji": {"type": "string"}
        }), &["chat", "message_id", "emoji"], &act),
        t("vote_poll", "Vote in a poll. Give the option texts; an empty list removes the vote.", json!({
            "chat": chat, "message_id": msg_id, "options": list_of("Option texts")
        }), &["chat", "message_id", "options"], &act),
        t("respond_event", "Answer an event invitation.", json!({
            "chat": chat, "message_id": msg_id,
            "answer": {"type": "string", "enum": ["going", "maybe", "not_going"]}
        }), &["chat", "message_id", "answer"], &act),
        t("schedule_message", "Schedule a text message to be sent later (needs full control).", json!({
            "to": chat, "text": {"type": "string"}, "at": {"type": "integer", "description": "Unix seconds, in the future"}
        }), &["to", "text", "at"], &act),
        t("cancel_scheduled", "Cancel a scheduled message.", json!({"id": {"type": "integer"}}), &["id"], &act),
        t("post_status", "Post a status update: text, or a photo/video from a local path.", json!({
            "text": {"type": "string"}, "path": {"type": "string"}, "caption": {"type": "string"}
        }), &[], &act),
        // ------------------------------------------------ boxes, quick replies, notes, board
        t("send_box", "Send a message laid out as a box: title, text, small print and options to choose from. Style 'poll' (default) lets anyone answer with one tap, 'numbers' is one text with numbered options, 'buttons' uses WhatsApp Business buttons (only if the user allowed them; may not show on every phone).", json!({
            "to": chat, "title": {"type": "string"}, "body": {"type": "string"}, "footer": {"type": "string"},
            "options": list_of("Up to 12 (poll), 10 (numbers) or 3 (buttons)"),
            "style": {"type": "string", "enum": ["poll", "numbers", "buttons"]}
        }), &["to"], &act),
        t("tap_button", "Answer a business message that has buttons or a list (kind 'buttons'), by the option's text or number.", json!({
            "chat": chat, "message_id": msg_id, "option": {"type": "string"}
        }), &["chat", "message_id", "option"], &act),
        t("needs_reply", "People whose last message hasn't been answered yet, longest waiting first (last 30 days; groups, muted and archived chats left out).", json!({
            "limit": {"type": "integer", "default": 30}
        }), &[], &read),
        t("list_quick_replies", "The user's saved answers (typed as /shortcut) and saved message boxes.", json!({}), &[], &read),
        t("save_quick_reply", "Save an answer under a /shortcut, or change the one that has it. The text may use {name}, {greeting}, {date}, {time}.", json!({
            "shortcut": {"type": "string"}, "text": {"type": "string"}
        }), &["shortcut", "text"], &act),
        t("delete_quick_reply", "Delete a saved answer.", json!({"shortcut": {"type": "string"}}), &["shortcut"], &act),
        t("get_chat_card", "What the user keeps about a chat: private note, board column, answers flows collected, reminders and the flow running there. None of it is visible to the other person.", json!({
            "chat": chat
        }), &["chat"], &read),
        t("update_chat_card", "Change the private note and/or the board column of a chat. Only what you pass changes.", json!({
            "chat": chat,
            "note": {"type": "string", "description": "Replaces the whole note"},
            "add_note": {"type": "string", "description": "Adds a line to the note"},
            "stage": {"type": "string", "description": "Board column (made if it's new); 'none' takes the chat off the board"}
        }), &["chat"], &act),
        t("get_board", "The board: its columns with the chats in each, and all reminders.", json!({}), &[], &read),
        t("add_reminder", "Remind the user about a chat at a time (a notification on this PC; nothing is sent).", json!({
            "chat": chat, "text": {"type": "string"}, "at": {"type": "integer", "description": "Unix seconds, in the future"},
            "unless_reply": {"type": "boolean", "description": "Drop it if they write before then"}
        }), &["chat", "text", "at"], &act),
        t("finish_reminder", "Tick off or cancel a reminder.", json!({"id": {"type": "integer"}}), &["id"], &act),
        // ------------------------------------------------ flows
        t("list_flows", "The user's flows (conversations built from blocks): what starts them, on or off, how often they ran, and where they're running now.", json!({}), &[], &read),
        t("get_flow", "One flow with all its blocks, in the format save_flow takes.", json!({"id": {"type": "integer"}}), &["id"], &read),
        t("save_flow", FLOW_HELP, json!({
            "flow": {"type": "object", "description": "The whole flow. With an 'id' it replaces that flow."}
        }), &["flow"], &act),
        t("set_flow", "Turn a flow on or off, or delete it. Turning one on needs full control.", json!({
            "id": {"type": "integer"}, "action": {"type": "string", "enum": ["enable", "disable", "delete"]}
        }), &["id", "action"], &risky),
        t("start_flow", "Start a flow in a chat now. Its messages follow the agent mode, like yours.", json!({
            "id": {"type": "integer"}, "chat": chat,
            "answers": {"type": "object", "description": "Answers it already has, as name: text"}
        }), &["id", "chat"], &act),
        t("stop_flow", "Stop the flow that is running in a chat.", json!({"chat": chat}), &["chat"], &act),
        // ------------------------------------------------ managing messages and chats
        t("edit_message", "Edit one of the user's own text messages.", json!({
            "chat": chat, "message_id": msg_id, "text": {"type": "string"}
        }), &["chat", "message_id", "text"], &act),
        t("delete_message", "Delete a message, for the user only or (own messages) for everyone. Needs full control.", json!({
            "chat": chat, "message_id": msg_id, "for_everyone": {"type": "boolean"}
        }), &["chat", "message_id"], &risky),
        t("star_message", "Star or unstar a message.", json!({
            "chat": chat, "message_id": msg_id, "starred": {"type": "boolean", "default": true}
        }), &["chat", "message_id"], &act),
        t("pin_message", "Pin or unpin a message at the top of its chat.", json!({
            "chat": chat, "message_id": msg_id, "pinned": {"type": "boolean", "default": true}
        }), &["chat", "message_id"], &act),
        t("mark_read", "Mark a chat's unread messages as read (sends read receipts).", json!({"chat": chat}), &["chat"], &act),
        t("chat_action", "Archive, pin, mute, favorite, mark unread, clear, delete, block or leave a chat. clear/delete/block/leave need full control.", json!({
            "chat": chat,
            "action": {"type": "string", "enum": ["archive", "unarchive", "pin", "unpin", "mute", "unmute", "favorite", "unfavorite", "mark_unread", "clear", "delete", "block", "unblock", "leave"]},
            "hours": {"type": "integer", "description": "For mute: how long; omit or 0 for always"}
        }), &["chat", "action"], &risky),
        t("set_typing", "Show or stop 'typing…' in a chat.", json!({
            "chat": chat, "typing": {"type": "boolean", "default": true}
        }), &["chat"], &act),
        t("add_to_list", "Add a chat to one of the user's lists, or take it out.", json!({
            "list": {"type": "string", "description": "List name or id"}, "chat": chat,
            "in_list": {"type": "boolean", "default": true}
        }), &["list", "chat"], &act),
        t("save_contact", "Save a phone number as a contact (synced to the phone).", json!({
            "phone": {"type": "string"}, "first_name": {"type": "string"}, "last_name": {"type": "string"}
        }), &["phone", "first_name"], &act),
        // ------------------------------------------------ groups
        t("create_group", "Create a group with these members.", json!({
            "subject": {"type": "string"}, "members": list_of("JIDs, numbers or names")
        }), &["subject", "members"], &act),
        t("update_group", "Change a group's subject and/or description (needs admin rights in the group).", json!({
            "chat": chat, "subject": {"type": "string"}, "description": {"type": "string"}
        }), &["chat"], &act),
        t("group_members", "Add, remove, promote to admin or demote group members. remove/demote need full control.", json!({
            "chat": chat, "action": {"type": "string", "enum": ["add", "remove", "promote", "demote"]},
            "members": list_of("JIDs, numbers or names")
        }), &["chat", "action", "members"], &risky),
        t("group_requests", "People waiting to join a group you're an admin of: list them, approve or decline.", json!({
            "chat": chat, "action": {"type": "string", "enum": ["list", "approve", "decline"]},
            "members": list_of("Who to approve or decline (JIDs from list); leave out for everyone waiting")
        }), &["chat", "action"], &act),
        t("group_settings", "Change a group's permissions (needs admin rights). Only the ones you pass change.", json!({
            "chat": chat,
            "only_admins_edit_info": {"type": "boolean"}, "only_admins_send": {"type": "boolean"}, "only_admins_add": {"type": "boolean"},
            "only_admins_share_link": {"type": "boolean"}, "approve_new_members": {"type": "boolean"},
            "members_can_report": {"type": "boolean"}, "advanced_privacy": {"type": "boolean"}
        }), &["chat"], &act),
        t("group_invite_link", "Get a group's invite link; reset=true makes a new one (old link stops working).", json!({
            "chat": chat, "reset": {"type": "boolean"}
        }), &["chat"], &act),
        t("set_disappearing", "Turn disappearing messages on or off in a chat.", json!({
            "chat": chat, "seconds": {"type": "integer", "enum": [0, 86400, 604800, 7776000], "description": "0 = off, 24 h, 7 days or 90 days"}
        }), &["chat", "seconds"], &act),
        // ------------------------------------------------ channels and profile
        t("update_channel", "Change the name and/or description of a channel you run.", json!({
            "channel": {"type": "string", "description": "Channel JID"}, "name": {"type": "string"}, "description": {"type": "string"}
        }), &["channel"], &act),
        t("find_username", "Find the person behind a WhatsApp username. Returns their JID if found.", json!({
            "username": {"type": "string", "description": "@name, or '@name 1234' when it's protected by a key"}
        }), &["username"], &read),
        t("follow_channel", "Follow a channel by its link (whatsapp.com/channel/…) or JID.", json!({
            "channel": {"type": "string"}
        }), &["channel"], &act),
        t("unfollow_channel", "Stop following a channel.", json!({"channel": {"type": "string"}}), &["channel"], &act),
        t("join_community_group", "Join one of a community's groups. Returns joined=false when the group's admins must approve (a request is sent).", json!({
            "community": {"type": "string", "description": "Community JID (…@g.us)"},
            "group": {"type": "string", "description": "Group JID (…@g.us) from list_communities"}
        }), &["community", "group"], &act),
        t("react_channel", "React to a channel update.", json!({
            "channel": {"type": "string"}, "post_id": {"type": "integer"}, "emoji": {"type": "string"}
        }), &["channel", "post_id", "emoji"], &act),
        t("set_profile", "Change the user's WhatsApp name and/or about text. Needs full control.", json!({
            "name": {"type": "string"}, "about": {"type": "string"}
        }), &[], &risky),
    ])
}

pub fn names() -> Vec<String> {
    definitions().as_array().map(|a| a.iter().filter_map(|t| t["name"].as_str().map(str::to_string)).collect()).unwrap_or_default()
}

fn s<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).filter(|v| !v.is_empty())
}
fn n(args: &Value, key: &str, default: u64) -> usize {
    args.get(key).and_then(Value::as_u64).unwrap_or(default) as usize
}
fn b(args: &Value, key: &str, default: bool) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(default)
}
fn req<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    s(args, key).ok_or_else(|| anyhow!("missing required argument '{key}'"))
}
fn strings(args: &Value, key: &str) -> Vec<String> {
    match args.get(key) {
        Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
        Some(Value::String(one)) => vec![one.clone()],
        _ => Vec::new(),
    }
}

/// Run a tool. `actor` is who asked (an agent's name for MCP and REST).
pub async fn call(core: &Arc<Core>, actor: &Actor, name: &str, args: &Value) -> Result<Value> {
    let actor = actor.clone();
    let chat = |key: &str| -> Result<String> { core.resolve_recipient(req(args, key)?).map(|j| core.canon(&j)) };
    Ok(match name {
        // ------------------------------------------------ reading
        "whatsapp_status" => {
            let (chats, messages, unread) = core.store.stats()?;
            json!({"connection": core.conn_state(), "me": core.wa.me(), "name": core.wa.my_name(),
                   "agent_mode": core.cfg().agent_mode, "send_limit_per_minute": core.cfg().agent_sends_per_minute,
                   "chats": chats, "messages": messages, "unread": unread})
        }
        "list_chats" => json!(crate::notice::readable_chats(core, core.store.list_chats_ext(
            s(args, "query").unwrap_or(""),
            b(args, "unread_only", false),
            b(args, "groups_only", false),
            args.get("archived").and_then(Value::as_bool),
            n(args, "limit", 30).min(500),
        )?)),
        "read_messages" => {
            let jid = chat("chat")?;
            let before = args.get("before_ts").and_then(Value::as_i64);
            json!({"chat": jid, "chat_name": core.display_name(&jid),
                   "messages": crate::notice::readable(core, core.store.messages(&jid, n(args, "limit", 40).min(500), before)?)})
        }
        "get_message" => {
            let jid = chat("chat")?;
            let m = core.message(&jid, req(args, "message_id")?)?;
            let quoted = if m.quoted_id.is_empty() { None } else { core.store.find_message(&jid, &m.quoted_id)? };
            let receipts = if m.from_me { core.store.receipts(&jid, &m.id).unwrap_or_default() } else { Vec::new() };
            let votes = if m.kind == "poll" { core.store.votes(&jid, &m.id).unwrap_or_default() } else { Vec::new() };
            json!({"message": m, "replies_to": quoted, "receipts": receipts,
                   "votes": votes.into_iter().map(|(who, opts)| json!({"voter": who, "options": opts})).collect::<Vec<_>>()})
        }
        "unread_digest" => {
            let chats = core.store.list_chats("", true, false, n(args, "max_chats", 20).min(100))?;
            let per = n(args, "max_messages_per_chat", 20).min(200);
            let mut out = Vec::new();
            for c in chats {
                let mut msgs = core.store.unread_incoming(&c.jid, per)?;
                msgs.reverse();
                out.push(json!({"chat": c.jid, "name": c.name, "unread": c.unread, "messages": msgs}));
            }
            json!({"chats": out})
        }
        "search_messages" => {
            let c = s(args, "chat").map(|c| core.resolve_recipient(c)).transpose()?;
            json!(crate::notice::readable(core, core.store.search(req(args, "query")?, c.as_deref(), n(args, "limit", 30).min(500))?))
        }
        "find_contacts" => json!(core.store.find_contacts(req(args, "query")?, n(args, "limit", 20).min(200))?),
        "chat_info" => {
            let jid = chat("chat")?;
            let row = core.store.get_chat(&jid)?;
            if jid.ends_with("@g.us") {
                json!({"chat": row, "group": core.wa.group_info(core, &jid).await?})
            } else {
                json!({"chat": row, "name": core.display_name(&jid), "saved_name": core.store.contact_name(&jid),
                       "about": core.wa.about(core, &jid).await})
            }
        }
        "groups_in_common" => {
            let jid = chat("chat")?;
            let list = core.wa.groups_in_common(core, &jid).await?;
            json!(list.into_iter().map(|(j, name)| json!({"jid": j, "name": name})).collect::<Vec<_>>())
        }
        "check_number" => json!({"jid": core.wa.check_number(req(args, "phone")?).await?}),
        "list_starred" => json!(core.store.starred(n(args, "limit", 50).min(500))?),
        "list_calls" => json!(core.store.calls(n(args, "limit", 50).min(500))?),
        "list_status_updates" => json!(core.store.statuses()?),
        "list_channels" => json!(core.wa.channels().await?),
        "read_channel" => json!(core.wa.channel_posts(req(args, "channel")?).await?),
        "list_communities" => json!(core.wa.communities().await?),
        "community_members" => {
            let people = core.wa.community_members(core, req(args, "community")?).await?;
            json!(people.into_iter().map(|(jid, name)| json!({"jid": jid, "name": name})).collect::<Vec<_>>())
        }
        "list_lists" => {
            let lists = core.wa.lists(core).await?;
            json!(lists.into_iter().map(|l| json!({"id": l.id, "name": l.name, "chats": l.chats})).collect::<Vec<_>>())
        }
        "list_scheduled" => json!(core.cfg().scheduled),
        "download_media" => {
            let jid = chat("chat")?;
            let id = req(args, "message_id")?;
            let path = if b(args, "sound", false) { core.sticker_sound(&jid, id).await? } else { core.download(&jid, id).await? };
            json!({"path": path})
        }
        "get_older_messages" => {
            let jid = chat("chat")?;
            match s(args, "message_id") {
                Some(id) => core.wa.history_before(core, &jid, id).await?,
                None => core.wa.older_from_phone(core, &jid).await?,
            }
            json!({"ok": true, "note": "asked the phone; they arrive within some seconds if it is online"})
        }
        "wait_for_messages" => {
            let c = s(args, "chat").map(|c| core.resolve_recipient(c)).transpose()?;
            // Subscribe first so nothing slips between the store check and the wait.
            let mut rx = core.events.subscribe();
            if let Some(since) = args.get("since_ts").and_then(Value::as_i64) {
                let stored: Vec<_> = crate::notice::readable(core, core.store.messages_since(since, c.as_deref(), 200)?).into_iter().filter(|m| !m.from_me).collect();
                if !stored.is_empty() {
                    return Ok(json!({"messages": stored, "timed_out": false}));
                }
            }
            let timeout = Duration::from_secs(args.get("timeout_seconds").and_then(Value::as_u64).unwrap_or(60).clamp(1, 300));
            let deadline = tokio::time::Instant::now() + timeout;
            let mut got = Vec::new();
            loop {
                let wait = if got.is_empty() { deadline } else { tokio::time::Instant::now() + Duration::from_millis(400) };
                match tokio::time::timeout_at(wait.min(deadline), rx.recv()).await {
                    Ok(Ok(AppEvent::Message(m))) if !m.from_me && c.as_ref().is_none_or(|x| *x == m.chat_jid) => got.push(m),
                    Ok(Ok(_)) | Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {}
                    Ok(Err(_)) | Err(_) => break,
                }
            }
            json!({"messages": got.iter().map(|m| json!({"chat_name": core.display_name(&m.chat_jid), "message": m})).collect::<Vec<_>>(),
                   "timed_out": got.is_empty()})
        }

        // ------------------------------------------------ sending
        "send_message" => {
            let to = chat("to")?;
            let text = req(args, "text")?;
            let mentions = strings(args, "mentions");
            if mentions.is_empty() {
                json!(core.send_text_reply(actor, &to, text, s(args, "reply_to")).await?)
            } else {
                core.agent_send_gate(&actor, "send a message with mentions")?;
                let jids: Vec<String> = mentions.iter().map(|m| core.resolve_recipient(m)).collect::<Result<_>>()?;
                let id = match s(args, "reply_to") {
                    Some(q) => core.wa.reply_to(core, &core.message(&to, q)?, &to, text, &jids).await?,
                    None => core.wa.send_with_mentions(core, &to, text, &jids).await?,
                };
                core.audit(&actor, "send", &format!("to {}: {}", core.display_name(&to), crate::core::clip(text)));
                json!({"Sent": {"id": id, "to": to}})
            }
        }
        "send_file" => {
            let to = chat("to")?;
            let path = file_arg(core, args)?;
            let opts = crate::wa::SendOpts { hd: b(args, "hd", core.cfg().hd_photos), sticker: b(args, "as_sticker", false), quote: s(args, "reply_to").map(|q| core.message(&to, q)).transpose()?.map(Box::new), ..Default::default() };
            json!({"id": core.send_file_opts(actor, &to, &path, s(args, "caption").unwrap_or(""), opts).await?})
        }
        "send_poll" => {
            let to = chat("to")?;
            let options = strings(args, "options");
            if !(2..=12).contains(&options.len()) {
                bail!("a poll needs 2 to 12 options");
            }
            core.agent_send_gate(&actor, "send this poll")?;
            let q = req(args, "question")?;
            let id = core.wa.send_poll(core, &to, q, &options, b(args, "multiple", false)).await?;
            core.audit(&actor, "send poll", &format!("to {}: {}", core.display_name(&to), crate::core::clip(q)));
            json!({"id": id})
        }
        "send_box" => {
            let to = chat("to")?;
            let style = match s(args, "style").unwrap_or("poll") {
                "numbers" => BoxStyle::Numbers,
                "buttons" => BoxStyle::Buttons,
                "poll" => BoxStyle::Poll,
                other => bail!("unknown style '{other}': use poll, numbers or buttons"),
            };
            let part = |k: &str| crate::desk::fill(s(args, k).unwrap_or(""), core, &to);
            let options = strings(args, "options");
            if options.len() > BoxMsg::limit(style) {
                bail!("this style takes up to {} options", BoxMsg::limit(style));
            }
            let b = BoxMsg { title: part("title"), body: part("body"), footer: part("footer"), options, style, ..Default::default() };
            json!(core.send_box(actor, &to, &b).await?)
        }
        "tap_button" => json!({"id": core.tap_button(actor, &chat("chat")?, req(args, "message_id")?, req(args, "option")?).await?}),
        "needs_reply" => {
            let now = chrono::Utc::now().timestamp();
            let mut v: Vec<_> = core.store.list_chats_ext("", false, false, Some(false), 3000)?.into_iter().filter(|c| crate::desk::needs_reply(c, now)).collect();
            v.sort_by_key(|c| c.last_ts);
            v.truncate(n(args, "limit", 30).min(300));
            json!(v.iter().map(|c| json!({"chat": c.jid, "name": c.name, "last_message": c.last_preview, "since_ts": c.last_ts, "hours": (now - c.last_ts) / 3600, "unread": c.unread})).collect::<Vec<_>>())
        }
        "list_quick_replies" => {
            let d = core.desk.get();
            json!({"replies": d.quick, "boxes": d.boxes})
        }
        "save_quick_reply" => {
            core.check_agent_can_act(&actor)?;
            let key = crate::desk::shortcut(req(args, "shortcut")?);
            if key.is_empty() {
                bail!("the shortcut is empty");
            }
            let text = req(args, "text")?.to_string();
            let id = core.desk.change(|d| {
                let old = d.quick.iter().find(|q| q.shortcut == key).cloned().unwrap_or_default();
                d.add_quick(crate::desk::QuickReply { shortcut: key.clone(), text, ..old })
            });
            core.audit(&actor, "save quick reply", &format!("/{key}"));
            json!({"id": id, "shortcut": key})
        }
        "delete_quick_reply" => {
            core.check_agent_can_act(&actor)?;
            let key = crate::desk::shortcut(req(args, "shortcut")?);
            let had = core.desk.change(|d| {
                let n = d.quick.len();
                d.quick.retain(|q| q.shortcut != key);
                d.quick.len() < n
            });
            if !had {
                bail!("no quick reply /{key}");
            }
            core.audit(&actor, "delete quick reply", &format!("/{key}"));
            json!({"ok": true})
        }
        "get_chat_card" => {
            let jid = chat("chat")?;
            let d = core.desk.get();
            let run = core.runs.get().runs.get(&jid).cloned();
            json!({"chat": jid, "name": core.display_name(&jid), "card": d.card(&jid),
                   "reminders": d.reminders.iter().filter(|r| r.chat == jid).collect::<Vec<_>>(),
                   "flow": run.map(|r| json!({"id": r.flow, "name": core.flows.get().get(r.flow).map(|f| f.name.clone()), "state": r.state, "answers": r.vars})),
                   "asked_to_stop": crate::flowrun::opted_out(core, &jid)})
        }
        "update_chat_card" => {
            let jid = chat("chat")?;
            core.check_agent_can_act(&actor)?;
            core.desk.change(|d| {
                d.edit_card(&jid, |c| {
                    if let Some(t) = args.get("note").and_then(Value::as_str) {
                        c.note = t.to_string();
                    }
                    if let Some(t) = s(args, "add_note") {
                        c.note = format!("{}\n{t}", c.note.trim_end()).trim_start().to_string();
                    }
                });
                if let Some(t) = args.get("stage").and_then(Value::as_str) {
                    d.set_stage(&jid, if t == "none" { "" } else { t });
                }
            });
            core.audit(&actor, "change note or board", &core.display_name(&jid));
            core.emit(AppEvent::ChatsChanged);
            json!(core.desk.get().card(&jid))
        }
        "get_board" => {
            let d = core.desk.get();
            let columns: Vec<Value> = d.stages.iter().map(|st| {
                let chats: Vec<Value> = d.cards.iter().filter(|(_, c)| c.stage == *st).map(|(j, c)| json!({"chat": j, "name": core.display_name(j), "since_ts": c.since, "note": c.note})).collect();
                json!({"column": st, "chats": chats})
            }).collect();
            json!({"columns": columns, "reminders": d.reminders})
        }
        "add_reminder" => {
            let jid = chat("chat")?;
            core.check_agent_can_act(&actor)?;
            let at = args.get("at").and_then(Value::as_i64).ok_or_else(|| anyhow!("missing 'at'"))?;
            let now = chrono::Utc::now().timestamp();
            if at <= now {
                bail!("'at' must be in the future");
            }
            let r = crate::desk::Reminder { id: crate::automation::next_id(), chat: jid.clone(), chat_name: core.display_name(&jid), text: req(args, "text")?.to_string(), at, made: now, unless_reply: b(args, "unless_reply", false), due: false };
            let id = r.id;
            core.desk.change(|d| d.reminders.push(r));
            core.audit(&actor, "add reminder", &core.display_name(&jid));
            core.emit(AppEvent::ChatsChanged);
            json!({"id": id})
        }
        "finish_reminder" => {
            core.check_agent_can_act(&actor)?;
            let id = args.get("id").and_then(Value::as_u64).ok_or_else(|| anyhow!("missing 'id'"))?;
            let had = core.desk.change(|d| {
                let n = d.reminders.len();
                d.reminders.retain(|r| r.id != id);
                d.reminders.len() < n
            });
            if !had {
                bail!("no reminder {id}");
            }
            core.audit(&actor, "finish reminder", "");
            core.emit(AppEvent::ChatsChanged);
            json!({"ok": true})
        }
        "list_flows" => {
            let (flows, runs) = (core.flows.get().flows.clone(), core.runs.get().clone());
            json!(flows.iter().map(|f| {
                let (started, finished) = runs.count.get(&f.id).copied().unwrap_or_default();
                let live: Vec<Value> = runs.runs.values().filter(|r| r.flow == f.id).map(|r| json!({"chat": r.chat, "name": core.display_name(&r.chat), "state": r.state})).collect();
                json!({"id": f.id, "name": f.name, "enabled": f.enabled, "trigger": f.trigger, "blocks": f.count(), "sends_without_approval": f.trusted,
                       "started": started, "finished": finished, "running_in": live, "missing": f.problems().iter().map(|p| p.1).collect::<Vec<_>>()})
            }).collect::<Vec<_>>())
        }
        "get_flow" => {
            let id = args.get("id").and_then(Value::as_u64).ok_or_else(|| anyhow!("missing 'id'"))?;
            json!(core.flows.get().get(id).cloned().ok_or_else(|| anyhow!("no flow {id}"))?)
        }
        "save_flow" => {
            core.check_agent_can_act(&actor)?;
            let f = flow_from_agent(args.get("flow").ok_or_else(|| anyhow!("missing 'flow'"))?)?;
            if f.id != 0 && core.flows.get().get(f.id).is_none() {
                bail!("no flow {}: leave the id out to make a new one", f.id);
            }
            let (name, missing) = (f.name.clone(), f.problems());
            // runs that are inside the old version would land on the wrong blocks
            core.runs.change(|r| r.runs.retain(|_, x| f.id == 0 || x.flow != f.id));
            let id = core.flows.change(|d| d.put(f));
            core.audit(&actor, "save flow", &name);
            core.emit(AppEvent::ChatsChanged);
            json!({"id": id, "enabled": false, "missing": missing.iter().map(|p| json!({"block": p.0, "what": p.1})).collect::<Vec<_>>()})
        }
        "set_flow" => {
            let id = args.get("id").and_then(Value::as_u64).ok_or_else(|| anyhow!("missing 'id'"))?;
            let f = core.flows.get().get(id).cloned().ok_or_else(|| anyhow!("no flow {id}"))?;
            let action = req(args, "action")?;
            match action {
                "enable" => {
                    core.agent_risky_gate(&actor, "turn on a flow")?;
                    if let Some((_, p)) = f.problems().first() {
                        bail!("this flow isn't finished: {p}");
                    }
                    core.flows.change(|d| d.flows.iter_mut().filter(|f| f.id == id).for_each(|f| f.enabled = true));
                }
                "disable" => {
                    core.check_agent_can_act(&actor)?;
                    core.flows.change(|d| d.flows.iter_mut().filter(|f| f.id == id).for_each(|f| f.enabled = false));
                }
                "delete" => {
                    core.agent_risky_gate(&actor, "delete a flow")?;
                    core.runs.change(|r| r.runs.retain(|_, x| x.flow != id));
                    core.flows.change(|d| d.flows.retain(|f| f.id != id));
                }
                other => bail!("unknown action '{other}'"),
            }
            core.audit(&actor, &format!("{action} flow"), &f.name);
            core.emit(AppEvent::ChatsChanged);
            json!({"ok": true})
        }
        "start_flow" => {
            let jid = chat("chat")?;
            let id = args.get("id").and_then(Value::as_u64).ok_or_else(|| anyhow!("missing 'id'"))?;
            let vars = args.get("answers").and_then(Value::as_object).map(|o| o.iter().map(|(k, v)| (k.clone(), v.as_str().map_or_else(|| v.to_string(), str::to_string))).collect()).unwrap_or_default();
            crate::flowrun::start(core, id, &jid, false, vars)?;
            core.audit(&actor, "start flow", &core.display_name(&jid));
            json!({"ok": true})
        }
        "stop_flow" => {
            let jid = chat("chat")?;
            core.check_agent_can_act(&actor)?;
            if !crate::flowrun::stop(core, &jid) {
                bail!("no flow is running in that chat");
            }
            core.audit(&actor, "stop flow", &core.display_name(&jid));
            json!({"ok": true})
        }
        "send_location" => {
            let to = chat("to")?;
            let lat = args.get("latitude").and_then(Value::as_f64).ok_or_else(|| anyhow!("missing 'latitude'"))?;
            let lon = args.get("longitude").and_then(Value::as_f64).ok_or_else(|| anyhow!("missing 'longitude'"))?;
            core.agent_send_gate(&actor, "send this location")?;
            let id = core.wa.send_location(core, &to, lat, lon, s(args, "name").unwrap_or("")).await?;
            core.audit(&actor, "send location", &format!("to {}", core.display_name(&to)));
            json!({"id": id})
        }
        "send_contact" => {
            let to = chat("to")?;
            let who = chat("contact")?;
            core.agent_send_gate(&actor, "share this contact")?;
            let id = core.wa.send_contact(core, &to, &core.display_name(&who), &who).await?;
            core.audit(&actor, "send contact", &format!("to {}", core.display_name(&to)));
            json!({"id": id})
        }
        "send_event" => {
            let to = chat("to")?;
            let start = args.get("start_ts").and_then(Value::as_i64).ok_or_else(|| anyhow!("missing 'start_ts'"))?;
            core.agent_send_gate(&actor, "create this event")?;
            let name = req(args, "name")?;
            let end = args.get("end_ts").and_then(Value::as_i64);
            let link = match s(args, "call_link") {
                Some(k) => Some(crate::calls::create_link(core, k == "video").await?),
                None => None,
            };
            let id = core.wa.send_event(core, &to, name, s(args, "description").unwrap_or(""), start, end, s(args, "place").unwrap_or(""), link).await?;
            core.audit(&actor, "send event", &format!("to {}: {}", core.display_name(&to), crate::core::clip(name)));
            json!({"id": id})
        }
        "forward" => {
            let jid = chat("chat")?;
            let to = strings(args, "to");
            if to.is_empty() {
                bail!("'to' needs at least one chat");
            }
            core.forward(actor, &jid, req(args, "message_id")?, &to).await?;
            json!({"ok": true})
        }
        "react" => {
            core.react(actor, &chat("chat")?, req(args, "message_id")?, args.get("emoji").and_then(Value::as_str).unwrap_or("")).await?;
            json!({"ok": true})
        }
        "vote_poll" => {
            let jid = chat("chat")?;
            core.check_agent_can_act(&actor)?;
            let poll = core.message(&jid, req(args, "message_id")?)?;
            core.wa.vote(core, &poll, &strings(args, "options")).await?;
            core.audit(&actor, "vote", &format!("in {}", core.display_name(&jid)));
            json!({"ok": true})
        }
        "respond_event" => {
            let jid = chat("chat")?;
            core.check_agent_can_act(&actor)?;
            let ev = core.message(&jid, req(args, "message_id")?)?;
            let answer = match req(args, "answer")? {
                "going" => 1,
                "not_going" => 2,
                "maybe" => 3,
                other => bail!("answer must be going, maybe or not_going, not '{other}'"),
            };
            core.wa.respond_event(core, &ev, answer).await?;
            core.audit(&actor, "answer event", &format!("in {}", core.display_name(&jid)));
            json!({"ok": true})
        }
        "schedule_message" => {
            let to = chat("to")?;
            let text = req(args, "text")?.to_string();
            let at = args.get("at").and_then(Value::as_i64).ok_or_else(|| anyhow!("missing 'at'"))?;
            if at <= chrono::Utc::now().timestamp() {
                bail!("'at' must be in the future");
            }
            core.agent_risky_gate(&actor, "schedule a message")?;
            let id = crate::automation::next_id();
            let item = crate::automation::Scheduled { id, chat: to.clone(), chat_name: core.display_name(&to), text: text.clone(), at };
            core.update_config(|c| c.scheduled.push(item));
            core.audit(&actor, "schedule", &format!("to {}: {}", core.display_name(&to), crate::core::clip(&text)));
            core.emit(AppEvent::ChatsChanged);
            json!({"id": id})
        }
        "cancel_scheduled" => {
            core.check_agent_can_act(&actor)?;
            let id = args.get("id").and_then(Value::as_u64).ok_or_else(|| anyhow!("missing 'id'"))?;
            let before = core.cfg().scheduled.len();
            core.update_config(|c| c.scheduled.retain(|x| x.id != id));
            if core.cfg().scheduled.len() == before {
                bail!("no scheduled message {id}");
            }
            core.audit(&actor, "cancel scheduled message", "");
            json!({"ok": true})
        }
        "post_status" => {
            core.agent_send_gate(&actor, "post this status")?;
            if s(args, "path").is_some() {
                core.wa.post_media_status(core, &file_arg(core, args)?, s(args, "caption").unwrap_or("")).await?;
            } else {
                core.wa.post_status(core, req(args, "text")?, 0xFF1E6E4F).await?;
            }
            core.audit(&actor, "post status", s(args, "text").or(s(args, "caption")).unwrap_or(""));
            json!({"ok": true})
        }

        // ------------------------------------------------ managing
        "edit_message" => {
            core.agent_send_gate(&actor, "edit this message")?;
            core.edit(actor, &chat("chat")?, req(args, "message_id")?, req(args, "text")?).await?;
            json!({"ok": true})
        }
        "delete_message" => {
            core.delete_message(actor, &chat("chat")?, req(args, "message_id")?, b(args, "for_everyone", false)).await?;
            json!({"ok": true})
        }
        "star_message" => {
            core.star(actor, &chat("chat")?, req(args, "message_id")?, b(args, "starred", true)).await?;
            json!({"ok": true})
        }
        "pin_message" => {
            core.pin_message(actor, &chat("chat")?, req(args, "message_id")?, b(args, "pinned", true)).await?;
            json!({"ok": true})
        }
        "mark_read" => json!({"marked": core.mark_read(actor, &chat("chat")?).await?}),
        "chat_action" => {
            let jid = chat("chat")?;
            let hours = args.get("hours").and_then(Value::as_i64).unwrap_or(0);
            let name = req(args, "action")?;
            if let "favorite" | "unfavorite" = name {
                core.set_favorite(actor, &jid, name == "favorite").await?;
                return Ok(json!({"ok": true}));
            }
            let action = match name {
                "archive" => ChatAction::Archive(true),
                "unarchive" => ChatAction::Archive(false),
                "pin" => ChatAction::Pin(true),
                "unpin" => ChatAction::Pin(false),
                "mute" if hours > 0 => ChatAction::Mute(chrono::Utc::now().timestamp() + hours * 3600),
                "mute" => ChatAction::Mute(-1),
                "unmute" => ChatAction::Mute(0),
                "mark_unread" => ChatAction::MarkUnread,
                "clear" => ChatAction::Clear,
                "delete" => ChatAction::Delete,
                "block" => ChatAction::Block(true),
                "unblock" => ChatAction::Block(false),
                "leave" => ChatAction::Leave,
                other => bail!("unknown action '{other}'"),
            };
            core.chat_action(actor, &jid, action).await?;
            core.emit(AppEvent::ChatsChanged);
            json!({"ok": true})
        }
        "set_typing" => {
            core.check_agent_can_act(&actor)?;
            core.wa.typing(&chat("chat")?, b(args, "typing", true)).await?;
            json!({"ok": true})
        }
        "add_to_list" => {
            core.check_agent_can_act(&actor)?;
            let jid = chat("chat")?;
            let want = req(args, "list")?;
            let lists = core.wa.lists(core).await?;
            let l = lists
                .iter()
                .find(|l| l.id == want || l.name.eq_ignore_ascii_case(want))
                .ok_or_else(|| anyhow!("no list '{want}'; lists: {}", lists.iter().map(|l| l.name.as_str()).collect::<Vec<_>>().join(", ")))?;
            let on = b(args, "in_list", true);
            core.wa.set_in_list(core, &l.id, &jid, on).await?;
            core.audit(&actor, if on { "add to list" } else { "remove from list" }, &format!("{} · {}", core.display_name(&jid), l.name));
            json!({"ok": true})
        }
        "save_contact" => {
            core.check_agent_can_act(&actor)?;
            let jid = core.resolve_recipient(req(args, "phone")?)?;
            core.wa.save_contact(core, &jid, req(args, "first_name")?, s(args, "last_name").unwrap_or("")).await?;
            core.audit(&actor, "save contact", &core.display_name(&jid));
            json!({"ok": true, "jid": jid})
        }

        // ------------------------------------------------ groups
        "create_group" => {
            core.agent_send_gate(&actor, "create this group")?;
            let members: Vec<String> = strings(args, "members").iter().map(|m| core.resolve_recipient(m)).collect::<Result<_>>()?;
            if members.is_empty() {
                bail!("a group needs at least one other member");
            }
            let subject = req(args, "subject")?;
            let jid = core.wa.create_group(core, subject, &members).await?;
            core.audit(&actor, "create group", subject);
            json!({"jid": jid})
        }
        "update_group" => {
            let jid = chat("chat")?;
            core.agent_send_gate(&actor, "change the group")?;
            if let Some(subj) = s(args, "subject") {
                core.wa.group_set_subject(core, &jid, subj).await?;
            }
            if let Some(d) = args.get("description").and_then(Value::as_str) {
                core.wa.group_set_description(&jid, d).await?;
            }
            core.audit(&actor, "change group", &core.display_name(&jid));
            json!({"ok": true})
        }
        "group_members" => {
            let jid = chat("chat")?;
            let op = req(args, "action")?;
            match op {
                "add" | "promote" => core.agent_send_gate(&actor, &format!("{op} members"))?,
                "remove" | "demote" => core.agent_risky_gate(&actor, &format!("{op} members"))?,
                other => bail!("action must be add, remove, promote or demote, not '{other}'"),
            }
            let members: Vec<String> = strings(args, "members").iter().map(|m| core.resolve_recipient(m)).collect::<Result<_>>()?;
            core.wa.group_members(&jid, op, &members).await?;
            core.audit(&actor, &format!("group {op}"), &core.display_name(&jid));
            json!({"ok": true})
        }
        "group_requests" => {
            let jid = chat("chat")?;
            let action = req(args, "action")?;
            let waiting = core.wa.join_requests(core, &jid).await?;
            if action == "list" {
                return Ok(json!({"waiting": waiting}));
            }
            let let_in = match action {
                "approve" => true,
                "decline" => false,
                other => bail!("action must be list, approve or decline, not '{other}'"),
            };
            core.agent_send_gate(&actor, &format!("{action} join requests"))?;
            let picked: Vec<String> = strings(args, "members").iter().map(|m| core.resolve_recipient(m)).collect::<Result<_>>()?;
            let who: Vec<String> = waiting.into_iter().map(|r| r.jid).filter(|j| picked.is_empty() || picked.contains(j)).collect();
            if who.is_empty() {
                bail!("nobody matching is waiting to join");
            }
            core.wa.answer_join_requests(&jid, &who, let_in).await?;
            core.audit(&actor, &format!("{action} join requests"), &format!("{} · {}", core.display_name(&jid), who.len()));
            json!({"ok": true, "count": who.len()})
        }
        "group_settings" => {
            let jid = chat("chat")?;
            core.agent_send_gate(&actor, "change group settings")?;
            let mut done = Vec::new();
            for (arg, key) in [
                ("only_admins_edit_info", "locked"),
                ("only_admins_send", "announce"),
                ("only_admins_add", "add"),
                ("only_admins_share_link", "link"),
                ("approve_new_members", "approval"),
                ("members_can_report", "reports"),
                ("advanced_privacy", "limit"),
            ] {
                if let Some(on) = args.get(arg).and_then(Value::as_bool) {
                    core.wa.group_setting(&jid, key, on).await?;
                    done.push(arg);
                }
            }
            if done.is_empty() {
                bail!("pass at least one setting to change");
            }
            core.audit(&actor, "group settings", &format!("{} · {}", core.display_name(&jid), done.join(", ")));
            json!({"ok": true, "changed": done})
        }
        "group_invite_link" => {
            let jid = chat("chat")?;
            let reset = b(args, "reset", false);
            if reset {
                core.agent_risky_gate(&actor, "reset the invite link")?;
            }
            json!({"link": core.wa.group_invite_link(&jid, reset).await?})
        }
        "set_disappearing" => {
            let jid = chat("chat")?;
            core.agent_send_gate(&actor, "change disappearing messages")?;
            let secs = args.get("seconds").and_then(Value::as_u64).unwrap_or(0) as u32;
            core.wa.set_disappearing(core, &jid, secs).await?;
            core.audit(&actor, "disappearing messages", &format!("{} · {secs}s", core.display_name(&jid)));
            json!({"ok": true})
        }

        // ------------------------------------------------ channels and profile
        "update_channel" => {
            let j = req(args, "channel")?;
            core.agent_send_gate(&actor, "change this channel")?;
            let (name, d) = (s(args, "name"), args.get("description").and_then(Value::as_str));
            if name.is_none() && d.is_none() {
                bail!("pass a name or a description");
            }
            core.wa.update_channel(core, j, name, d).await?;
            core.audit(&actor, "change channel", &core.display_name(j));
            json!({"ok": true})
        }
        "find_username" => {
            let q = req(args, "username")?;
            let q = if q.starts_with('@') { q.to_string() } else { format!("@{q}") };
            json!({"jid": core.wa.find_username(core, &q).await?})
        }
        "join_community_group" => {
            core.check_agent_can_act(&actor)?;
            let (c, g) = (req(args, "community")?, req(args, "group")?);
            let joined = core.wa.join_community_group(core, c, g).await?;
            core.audit(&actor, "join community group", &core.display_name(g));
            json!({"ok": true, "joined": joined})
        }
        "follow_channel" => {
            core.check_agent_can_act(&actor)?;
            let c = req(args, "channel")?;
            let jid = if c.ends_with("@newsletter") { c.to_string() } else { core.wa.find_channel(c).await?.jid };
            core.wa.follow_channel(&jid).await?;
            core.audit(&actor, "follow channel", &jid);
            json!({"ok": true, "jid": jid})
        }
        "unfollow_channel" => {
            core.check_agent_can_act(&actor)?;
            core.wa.leave_channel(req(args, "channel")?).await?;
            core.audit(&actor, "unfollow channel", req(args, "channel")?);
            json!({"ok": true})
        }
        "react_channel" => {
            core.check_agent_can_act(&actor)?;
            let post = args.get("post_id").and_then(Value::as_u64).ok_or_else(|| anyhow!("missing 'post_id'"))?;
            core.wa.react_channel(req(args, "channel")?, post, args.get("emoji").and_then(Value::as_str).unwrap_or("")).await?;
            json!({"ok": true})
        }
        "set_profile" => {
            core.agent_risky_gate(&actor, "change the profile")?;
            if let Some(nm) = s(args, "name") {
                core.wa.set_push_name(nm).await?;
            }
            if let Some(a) = args.get("about").and_then(Value::as_str) {
                core.wa.set_about(core, a).await?;
            }
            core.audit(&actor, "change profile", "");
            json!({"ok": true})
        }
        other => bail!("unknown tool '{other}'. Tools: {}", names().join(", ")),
    })
}

/// The file to send: a local path, an http(s) URL (downloaded first) or base64 data.
fn file_arg(core: &Core, args: &Value) -> Result<PathBuf> {
    if let Some(p) = s(args, "path") {
        let p = PathBuf::from(p);
        // On a server the caller is on another computer: only files Kestrel has for messages, never
        // the session, the settings or anything else on that machine.
        if cfg!(not(feature = "desktop")) && !["media", "outgoing"].iter().any(|d| p.canonicalize().is_ok_and(|p| core.data_dir.join(d).canonicalize().is_ok_and(|d| p.starts_with(d)))) {
            bail!("this is a server, so 'path' can only be a file from download_media. Use 'url', or 'base64' with 'filename'");
        }
        if !p.is_file() {
            bail!("no file at {}", p.display());
        }
        return Ok(p);
    }
    let dir = core.data_dir.join("outgoing");
    std::fs::create_dir_all(&dir)?;
    let safe = |name: &str| -> String {
        let n: String = name.chars().map(|c| if c.is_alphanumeric() || ".-_ ".contains(c) { c } else { '_' }).collect();
        let n = n.trim_matches(|c| c == '.' || c == ' ').to_string();
        if n.is_empty() { "file".into() } else { n }
    };
    let stamp = chrono::Utc::now().timestamp_millis();
    if let Some(url) = s(args, "url") {
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            bail!("url must start with http:// or https://");
        }
        let name = s(args, "filename").map(str::to_string).unwrap_or_else(|| url.split(['?', '#']).next().unwrap_or("").rsplit('/').next().unwrap_or("file").to_string());
        let mut resp = crate::net::agent(120).get(url).call().map_err(|e| anyhow!("download failed: {e}"))?;
        let bytes = resp.body_mut().with_config().limit(100 * 1024 * 1024).read_to_vec().map_err(|e| anyhow!("download failed: {e}"))?;
        let path = dir.join(format!("{stamp}-{}", safe(&name)));
        std::fs::write(&path, bytes)?;
        return Ok(path);
    }
    if let Some(data) = s(args, "base64") {
        let name = req(args, "filename")?;
        let bytes = base64_decode(data).ok_or_else(|| anyhow!("'base64' is not valid base64"))?;
        let path = dir.join(format!("{stamp}-{}", safe(name)));
        std::fs::write(&path, bytes)?;
        return Ok(path);
    }
    bail!("give 'path', 'url' or 'base64' with 'filename'")
}

/// A flow an agent wrote: always off, and never allowed to send without the user's say.
fn flow_from_agent(v: &Value) -> Result<crate::flows::Flow> {
    // some clients send objects as text
    let mut f: crate::flows::Flow = match v {
        Value::String(t) => serde_json::from_str(t),
        v => serde_json::from_value(v.clone()),
    }
    .map_err(|e| anyhow!("that isn't a flow: {e}"))?;
    f.enabled = false;
    f.trusted = false;
    if f.name.trim().is_empty() {
        f.name = "New flow".into();
    }
    if !matches!(f.scope.as_str(), "private" | "all" | "chats") {
        bail!("scope must be private, all or chats");
    }
    Ok(f)
}

/// Standard or URL-safe base64, padding optional, whitespace ignored.
pub(crate) fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let s = s.split_once(";base64,").map(|(_, d)| d).unwrap_or(s); // data: URLs
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_works() {
        assert_eq!(base64_decode("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(base64_decode("aGVsbG8").unwrap(), b"hello");
        assert_eq!(base64_decode("data:text/plain;base64,aGk=").unwrap(), b"hi");
        assert!(base64_decode("a$b").is_none());
    }

    #[test]
    fn an_agents_flow_is_off_and_follows_the_agent_mode() {
        let f = flow_from_agent(&json!({"name": "Hi", "enabled": true, "trusted": true, "trigger": {"on": "keywords", "words": ["price"]}, "steps": [
            {"do": "menu", "title": "Pick", "ways": [{"text": "A", "steps": [{"do": "message", "text": "You chose A"}]}, {"text": "B"}]},
            {"do": "if", "cases": [{"test": {"if": "answer", "name": "x", "op": "filled"}, "steps": [{"do": "read"}]}]},
            {"do": "stop"}
        ]})).unwrap();
        assert!(!f.enabled && !f.trusted);
        assert_eq!(f.count(), 5);
        assert!(flow_from_agent(&json!({"steps": [{"do": "dance"}]})).unwrap_err().to_string().contains("dance"));
        assert!(flow_from_agent(&json!("{\"scope\": \"everyone\"}")).is_err());
    }

    #[test]
    fn every_tool_has_a_schema() {
        let defs = definitions();
        let arr = defs.as_array().unwrap();
        assert_eq!(arr.len(), 75);
        let mut seen = std::collections::HashSet::new();
        for t in arr {
            let name = t["name"].as_str().unwrap();
            assert!(seen.insert(name.to_string()), "duplicate tool {name}");
            assert_eq!(t["inputSchema"]["type"], "object");
            assert!(!t["description"].as_str().unwrap().is_empty());
        }
    }
}
