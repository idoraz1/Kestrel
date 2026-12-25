<img src="assets/kestrel.svg" width="72" align="left" alt="">

# Kestrel

A fast, native WhatsApp client for Windows, with a built-in API for AI agents and workflows. Free and open source.

[**Download for Windows**](https://github.com/idoraz1/Kestrel/releases/latest) · [Report a bug](https://github.com/idoraz1/Kestrel/issues/new?template=bug_report.yml) · [Suggest a feature](https://github.com/idoraz1/Kestrel/issues/new?template=feature_request.yml) · [What's new](CHANGELOG.md)

![A group chat in Kestrel](docs/img/chat.png)

> [!WARNING]
> **Kestrel is unofficial.** It isn't made by, connected to or approved by WhatsApp or Meta. It talks to WhatsApp through the open-source [`whatsapp-rust`](https://github.com/jlucaso1/whatsapp-rust) library, which is against WhatsApp's Terms of Service. **WhatsApp can ban numbers that use unofficial apps**, above all ones that send many messages or write to people who never wrote to them. Use it at your own risk, keep the send limit low, and don't use it for bulk or cold messaging.

## What it does

- **Chats like you know them:** the same layout and shortcuts as WhatsApp on the desktop: groups, communities, channels, status, photos, voice notes, stickers, polls, and voice and video calls.
- **Fast:** a native window with no browser inside. Your chats are in a local database, so searching and scrolling don't wait for a server.
- **English and [Hebrew](docs/img/hebrew.png):** the whole app, right to left included, whatever language your phone uses.
- **AI when you ask for it:** summaries, suggested replies and translation with your own Claude API key.
- **Flows, boards and reminders:** automatic conversations built from blocks, quick replies, private notes and follow-ups.
- **Always on, if you like:** a [small server of your own](docs/SERVER.md) keeps flows and scheduled messages running while your PC is off, and opens Kestrel in any browser, on your phone too.
- **For AI agents:** 75 tools over MCP and REST, live events and webhooks. You choose whether agents may send, must ask first, or can only read.

| Flows | Agents & MCP |
|---|---|
| ![A flow built from blocks](docs/img/flow.png) | ![What agents may do](docs/img/agents.png) |

[`docs/SCREENS.md`](docs/SCREENS.md) lists every screen and what is still missing.

## Install

You need Windows 10 (1809) or newer, 64-bit.

1. Download **Kestrel-x.y.z-Setup.exe** from the [latest release](https://github.com/idoraz1/Kestrel/releases/latest) and run it. It installs for you only and doesn't need admin rights. There's also a zip that runs without installing.
2. Windows may say *"Windows protected your PC"*, because Kestrel isn't code-signed yet. Choose **More info → Run anyway**. To be sure that the file is the real one, compare `Get-FileHash Kestrel-x.y.z-Setup.exe` with `SHA256SUMS.txt` in the release.
3. On your phone, open WhatsApp → **Settings → Linked devices → Link a device** and scan the code. Your phone stays the main device, and your history arrives in the background.

**Updates:** Kestrel asks GitHub for a new version when it starts and every six hours, downloads it and checks its SHA-256. It installs only when you click **Restart**. You can turn this off in **Settings → Help**. The zip only tells you that a new version is out.

## Your data

- Messages, files and settings are in `%APPDATA%\Kestrel` on your computer. There's no Kestrel company server, and it collects no statistics.
- If you [make a server of your own](docs/SERVER.md), it keeps a second copy of your messages and its own linked session, in the account or on the machine you chose. Your PC sends it your flows, notes and settings; your Claude key only if you turn that on.
- Kestrel connects to WhatsApp; to GitHub for updates; to Anthropic, only when you use an AI feature or a rule you switched on; to your own server and Fly.io, only if you set that up; and to the addresses you give it (webhooks, link previews, web requests in flows).
- `session.db` in that folder is your linked session. **Anyone who has it can read your WhatsApp**, so never send that folder to anyone.

## Support Kestrel

Kestrel is free, and everything in it is free for everyone. Good bug reports and a ⭐ help a lot.

If you'd like to give something back, you can [buy its maker a coffee on Ko-fi](https://ko-fi.com/kestrelapp). Payments happen on that page, and Kestrel never sees them.

## Always on

*Needs Kestrel 0.2.0 or newer.*

Flows, auto-replies and scheduled messages stop when your PC is off, unless a server runs them. **AI → Always on** makes one in your own Fly.io account with a few clicks, or connects to any Linux machine you have: a Raspberry Pi, an old laptop, or a free one in the cloud. You also get Kestrel in a browser, for your phone and other computers.

[**The guide**](docs/SERVER.md) compares the choices and what they cost.

## Agent access

Open **Agents & MCP** to see the endpoint and token, and to pick a mode:

| Mode | What agents can do |
|---|---|
| **Full control** (default) | Read, send, react, and mark chats as read, up to *N* sends per minute |
| **Approve sends** | Read. Anything an agent sends waits there until you approve or reject it. |
| **Read only** | Read only |

Every agent action is recorded in the **Activity** log with the agent's name.

### Claude Code / any MCP client

Click **Copy Claude Code setup** on that page, or run:

```bash
claude mcp add --transport http kestrel http://127.0.0.1:7777/mcp --header "Authorization: Bearer <TOKEN>"
```

MCP tools:

| Tool | Purpose |
|---|---|
| `whatsapp_status` | Connection state, agent mode, counts |
| `list_chats` | Chats with previews and unread counts (filters: query, unread, groups) |
| `read_messages` | One chat's history, paged with `before_ts` |
| `unread_digest` | Every unread chat together with its unread messages ("what did I miss?") |
| `search_messages` | Full-text search over all messages (FTS5, prefix match) |
| `find_contacts` | Name or number lookup that returns JIDs |
| `send_message` | Send text as you (goes through the policy and the rate limit) |
| `mark_read` | Send read receipts for a chat |
| `react` | Emoji reaction on a message |
| `wait_for_messages` | Wait until new incoming messages arrive. Use it to build auto-responders. |
| `group_requests`, `group_settings`, `group_members` | Run a group: who may join, permissions, members |
| `update_channel` | Change a channel you run |
| `find_username` | Find a person by @username |
| `send_box`, `tap_button` | Send a tidy message with a title and options; tap an option someone sent |
| `list_quick_replies`, `save_quick_reply` | Your saved answers |
| `needs_reply`, `get_board`, `update_chat_card`, `add_reminder` | Who waits for an answer, the board, private notes, follow-up reminders |
| `list_flows`, `save_flow`, `start_flow`, `stop_flow` | Build and run block-by-block conversations. A flow made by an agent starts switched off, and follows the agent mode. |

These are the main ones. `GET /api/tools` lists all 75.

A recipient or chat can be given as a JID (`972501234567@s.whatsapp.net`, `…@g.us`), a phone number in any format, or a chat or contact name.

## Flows, message boxes and the board

The **AI** page has the tools people otherwise buy as WhatsApp add-ons:

- **Flows:** drag blocks onto a canvas: messages, boxes with options, questions that keep the answer, conditions, opening hours, waits, Claude, web requests, notes, lists, reminders and handing over to you. Nine ready-made flows to start from, and a pretend chat to try them in.
- **Message boxes and quick replies:** a title, a text and options to tap (sent as a WhatsApp poll, which works for everyone, or as a numbered list). Write `/` in a chat for your saved answers; Kestrel also offers the ones that fit what they wrote.
- **Board and reminders:** chats in columns you drag along, a private note on each chat, and "remind me if they don't answer".

Flows follow the agent mode: under **Approve sends** each message waits for your OK, unless you allow that one flow to send by itself. A flow always stops when they write "stop", and when you answer the chat yourself.

### REST

Every request needs `Authorization: Bearer <TOKEN>`. Add `X-Agent-Name: my-bot` to label your actions in the activity log.

```
GET  /api/status
GET  /api/chats?q=&unread=true&groups=false&limit=50
GET  /api/chats/{jid-or-name}/messages?limit=50&before=<unix>
GET  /api/search?q=invoice&chat=<jid>&limit=50
GET  /api/contacts?q=dan
GET  /api/pending
POST /api/send   {"to": "Maya", "text": "hi"}
POST /api/read   {"chat": "Maya"}
POST /api/react  {"chat": "<jid>", "message_id": "<id>", "emoji": "👍"}
WS   /api/events?token=<TOKEN>      live JSON events: message, connection, typing, …
```

### Webhooks

Add URLs under **Agents & MCP**. Every new message is sent as a POST:
`{"type":"message","chat_name":"…","message":{chat_jid,id,sender,sender_name,from_me,ts,kind,text}}`.
This works with n8n, Zapier, Make, or your own service.

## Build it yourself

You need [Rust](https://rustup.rs) (stable), the Visual Studio C++ Build Tools and [CMake](https://cmake.org/download/) (it builds libopus).

```powershell
git clone https://github.com/idoraz1/Kestrel
cd Kestrel
cargo run --release
```

| Option | Meaning |
|---|---|
| `--headless` | No window: only syncing and the agent API. If no phone is linked yet, the QR code is printed in the terminal. |
| `--data-dir <DIR>` | Where the session, messages and settings are kept. Default: `%APPDATA%\Kestrel`. |
| `KESTREL_OFFLINE=1` | For development: doesn't connect to WhatsApp and only shows what's stored. |

The server for Linux has no window, calls or sound: `cargo build --release --no-default-features --features server`.

See [CONTRIBUTING.md](CONTRIBUTING.md) before you send a change.

## Architecture

```
src/
  main.rs        startup, Tokio runtime, --headless
  core.rs        shared state, config, agent policy (modes, rate limit, approvals), audit, actions
  wa.rs          WhatsApp session (whatsapp-rust): events → store, history sync, sending
  store.rs       SQLite WAL + FTS5: chats, messages, contacts, calls, audit
  calls.rs, av.rs, video.rs   calls, sound, camera and screen sharing
  automation.rs  auto-replies, scheduled messages
  flows.rs, flowrun.rs        flows: the blocks, and running them
  boxes.rs, desk.rs           message boxes; quick replies, notes, the board, reminders
  tools.rs       every agent tool, shared by MCP and REST
  api.rs, mcp.rs REST, WebSocket events, webhooks (127.0.0.1 only on a PC); the MCP server
  web.rs, web/   Kestrel in a browser: signing in, and the page itself
  sync.rs, link.rs, fly.rs    your always-on server: what the two share, talking to it, making one on Fly.io
  update.rs      new versions from GitHub
  ui.rs, ui/     the egui desktop UI; ui/text.rs lays out Hebrew and Arabic, ui/i18n.rs holds the Hebrew
```

Files in the data dir: `session.db` (WhatsApp keys; treat it like a password), `kestrel.db` (your messages), `config.json` (API port, token, agent mode, webhooks), `flows.json`, `flow_runs.json` and `desk.json` (flows; quick replies, boxes, notes, the board), `web.json` (the page's password, hashed) and `server.json` (how to reach your server).

## Licence and credits

Kestrel is free software under the [GNU General Public License v3](LICENSE). WhatsApp is a trademark of WhatsApp LLC; the name is used here only to say what Kestrel works with.

It stands on [`whatsapp-rust`](https://github.com/jlucaso1/whatsapp-rust), [egui](https://github.com/emilk/egui), [Tokio](https://tokio.rs), SQLite, libopus, libwebp and many others: `THIRD-PARTY-NOTICES.txt` in every release has all of them with their licences. The icons are drawn from [Lucide](https://lucide.dev) (ISC License, © Lucide Contributors; parts from Feather, MIT License, © Cole Bemis). Emoji are drawn with Windows' own font. `vendor/epaint` is a copy of egui's epaint 0.38.1 with one small change.
