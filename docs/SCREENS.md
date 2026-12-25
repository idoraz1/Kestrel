# Kestrel, screen by screen

What each screen has, next to WhatsApp on the desktop (late 2026). The aim is the same layout and habits, plus improvements.

Status:
- `[x]` built and checked on screen
- `[c]` compiles and passes tests, but not yet seen on screen, or needs a live account to confirm (calls, joining, posting)
- `[~]` partly there (what's missing follows)
- `[ ]` missing
- `[-]` deliberately left out (reason given)

---

## 0. Shell
- [x] Three columns: rail · list pane (resizable) · content pane; mirrored in Hebrew
- [x] Content pane empty state when nothing is open
- [x] Connection banner (connecting / offline / QR pairing)
- [~] App lock screen · [c] "App lock" in the ⋮ menu (locks now, or sets a password)
- [x] Empty content pane: "🔒 Your personal messages are end-to-end encrypted" at the bottom, like WhatsApp
- [x] Every text box starts on the side of its language (like the web's dir="auto"): Hebrew text and Hebrew placeholders on the right, English on the left; search boxes, captions and descriptions show typed Hebrew right to left
- [x] Editing Hebrew works like in a Hebrew editor in every text box: the caret, clicking into a word, selecting, double click, and the arrow keys (left goes on, right goes back), also with English in the line
- [x] Open a chat in a new window: right-click → Open in new window, or double-click the chat. Each window has its own draft, search and info panel; Ctrl+W closes it

## 1. Rail (left edge)
- [x] Chats, with unread badge
- [x] Calls, with missed-calls badge (clears when the tab is opened)
- [x] Status, with a dot for new updates
- [x] Channels, with unread badge
- [x] Communities
- [x] AI (Kestrel: auto-replies, scheduled, Claude)
- [x] Agents & MCP (restored: agent modes, approvals, activity, tool list)
- [x] Starred messages
- [x] Settings · own profile photo at the bottom
- [-] Meta AI: not part of a third-party client; Kestrel has Claude instead

## 2. Chats tab: list pane
### Header
- [x] Title "Chats" · New chat (pencil) · ⋮ menu
- [c] ⋮ menu: New group · New community · Starred messages · Select chats · Mark all as read · App lock · Settings · Log out
### Search and filters
- [x] Search box (Ctrl K) with results for chats, messages and contacts; chat with a typed number
- [x] Chips: All · Unread · Favorites · Groups · Needs reply (Kestrel); the row scrolls with the wheel or its arrow
- [x] Custom lists as chips, plus a "+" chip to create one
- [x] Archived row with count · Locked chats row
### Chat row
- [x] Photo · name · preview · time · unread badge · pinned · muted · ticks · "typing…" · draft
- [x] @ badge when you're mentioned · reaction indicator
- [x] Resting the mouse on the last message shows all of it (sender, picture, time) without marking the chat as read
- [x] Preview shows @mentions as names and drops *bold*/_italic_ markers, like WhatsApp
- [x] Chats badge on the rail counts unread chats in the inbox (not channel posts, archived or locked chats)
### Right-click / chevron menu
- [c] Favorites are WhatsApp's own list, in its order, and changes go both ways (`favorites_synced` marks the first read; Kestrel never writes the list before having read it)
- [x] An arrow shows on the row under the mouse and opens the same menu as a right-click. Also on channels, group members, calls, favorites, lists, flows, quick replies and the board
- [x] Archive · Mute (8 h / 1 week / Always) · Pin · Mark unread/read · Favorite · Block/Exit · Clear · Delete · Close · Lock chat
- [c] Add to list
### New chat pane
- [x] Search contacts · chat with a number · [c] find someone by @username · New group (pick members, name)
- [c] New contact (type the number and name; saved to the phone too) · New community

## 3. Conversation
### Header
- [x] Photo + name; subtitle (online / last seen / typing / members); click → info panel
- [x] Voice and video call buttons, in groups too (groups ask who to ring) · [c] the calls themselves need a live account
- (An earlier version of this page said whatsapp-rust's calls are voice only. That was wrong: it carries H.264 video, screen sharing, group calls and call links.)
- [x] Search in chat · ⋮ menu (Info, Select, Mute, Disappearing, Favorite, Close, Report, Block/Exit, Clear, Delete)
- [c] ⋮ → Add to list
- [x] Group subtitle "N online · names", for groups of up to 25: members are followed about three a second while the group is open, and dropped when you leave it · [c] needs a live account
### Bubbles
- [x] Text, formatting, Hebrew/RTL, wrapping, large emoji, day dividers, unread divider, scroll-to-bottom with count
- [x] A chat opens exactly at its last message, or at the first unread one, in one frame; what you're reading stays put when older messages or photos load above it
- [x] Older messages load by themselves near the top · [c] then "Get older messages from your phone"
- [x] The time sits beside the last line of the text when there's room, like WhatsApp's
- [x] Only the messages near the screen are drawn, so a chat with thousands scrolls like a short one; a wheel notch moves as far as in a browser (Windows' own setting)
- [x] Ticks: ✓ sent, ✓✓ got there, blue read. In a group they wait for everyone, like WhatsApp's · [c] Kestrel asks the phone once per chat for the ticks of its last 50 messages
- [c] Photos, stickers, videos and voice notes from the first import came without the data needed to open them. When one is on screen, Kestrel asks the phone for that stretch (50 messages, once, one request at a time); also `get_older_messages` for AI agents
- [c] Reading a chat on the phone clears it here, up to the message that was read
- [x] Stickers that move play three times, and again under the mouse · [x] stickers with a sound: a speaker on the sticker, click to play or stop (nothing plays by itself)
- [x] Sender names and colours · ticks · edited · deleted · forwarded · quoted reply (jumps to the original)
- [x] Photos (viewer) · videos · GIFs · stickers · voice notes (speed) · audio · documents (PDF preview) · location · polls · contact cards
- [c] Reactions pill like WhatsApp: top 3 emoji + count; click → who reacted, click your own to remove
- [c] Hover smiley beside the bubble (quick reactions) and a forward arrow on media
- [x] Event card with RSVP (Going / Maybe / Can't go)
- [x] Event card: end time · [c] location (opens the map), call link, "canceled"
- [x] Upcoming events: a banner over the group (the next event within 7 days; click jumps to it, ✕ hides it) and "Upcoming events" in group info
- [c] Contact card → Add contact
- [~] View-once (placeholder: open on the phone)
- [~] System messages · [x] joined / left / added / removed name both people, and every name or number can be clicked (message, mention, call, copy number, add contact) · [c] "Your security code with … changed" (only in existing chats)
- [x] @mentions: the name, or the number written like WhatsApp ("@+972 50-000-0000"), in mention blue · [c] click opens that person's chat
- [x] Phone numbers written like WhatsApp ("+972 50-123-4567", "+1 (555) 123-4567") in contact info, sender names, previews; kept in one piece inside Hebrew
- [x] People you haven't saved: "~their WhatsApp name" with the number beside it (bubbles, chat list, header, members, calls, search)
- [x] Album: 4+ photos sent together show as one 2×2 tile with "+N"; click opens that photo, right-click selects them all
### Message menu (hover chevron / right-click)
- [x] Right-click works anywhere on a message, on its photo or link too; each photo of an album has its own menu
- [x] Copy image · Copy link
- [x] Double-click a message, or the empty space on its line, to reply · Ctrl+↑ / Ctrl+↓ choose the message to reply to · click the reply bar to see it
- [c] Reply with a voice note, photo, file, sticker or GIF · @mentions in a reply · "Reply privately" goes to the person's own chat, and its quote opens the group at that message
- [x] The reply you started is kept per chat, with the draft · after following a quote the down arrow first goes back
- [x] React · Reply · Reply privately · Message sender · Copy · Forward · Download · Pin · Star · Edit · Info · Select · Report · Delete (for me / everyone) · Save as
- [c] Admins can delete other members' messages for everyone · Report to admins (when the group allows it)
- [c] Files that expired on WhatsApp's servers: Kestrel asks your phone to upload them again
- [x] Shift+click selects everything in between
- [x] Multi-select bar: Star · Delete · Forward · Download · Copy
### Composer
- [x] Right-click in any text box: Cut · Copy · Paste · Select all, after the spelling suggestions
- [x] Formatting bar over selected text · just start typing, without clicking the box · ↑ edits your last message
- [x] `/` quick replies · `:` emoji by name · `@` people · the emoji panel has search and sections, without the emoji this Windows can't draw
- [x] Enter to send · emoji picker · attach (Document, Photos & videos, Contact, Poll, Event, Location) · drag & drop · paste · send screen with editing · reply/edit bars · @mentions · draft per chat
- [c] Create event: optional end time, location and a voice or video call link
- [x] Voice note recording
- [x] GIF and sticker tabs in the emoji panel (Ctrl Alt G / Ctrl Alt S)
- [x] Link preview while typing (Kestrel fetches it only while you type a link)
- [x] Create a sticker: Attach → New sticker; crop, draw and add text on the send screen; sent as a 512×512 WebP sticker (also `send_file` with `as_sticker` for AI agents) · [c] sending needs your account
- [x] Spell check while typing (Windows' own dictionaries, English and Hebrew): red squiggles, right-click → suggestions / Add to dictionary / Ignore
- [x] Replace text with emoji: ":)" becomes 🙂 as you type
- [x] Camera: Attach → Camera (also for status, profile, group and channel photos); it opens only when you click and closes with the screen · [c] tested with a drawn picture, not your camera
### Info panel
- [x] Contact: photo, name, number, about, media/links/docs, starred, mute, disappearing, lock, encryption, favorite, block, report, delete
- [c] Groups in common
- [x] Group: subject, description, created, media, permissions (admins), members (search, admin actions), invite link, exit, report
- [x] Group admins: photo (take, upload, remove) · Waiting to join (approve / decline / all) · Reported to admins · switches for the invite link, reports and Advanced chat privacy · [c] the actions need your account
- [x] Your tag in this group; members' tags show beside their names and in the member list · [c] saving needs your account
- [x] Group "Notify for": All messages / Highlights (mentions, replies to you, your contacts) · [c] the filtering itself needs live messages
- [x] Order like WhatsApp: about/description → upcoming events → media → chat settings → members (or groups in common) → exit/block/report

## 4. Calls tab
- [x] List pane: title, ⋮ (Clear call log, asks first), "New call" (+), search
- [x] Only the clicked row is highlighted · favorites come from every chat (not the filtered list), @lid contacts included
- [x] Favorites section with call buttons
- [x] Recent: calls grouped per person and day with a count, red for missed, ↙/↗ direction, call-back button, right-click (Message, Call, Remove from call log)
- [x] Content pane: "Make calls from your computer" with New call and Call a number
- [x] Call info: photo, name, Message / Voice call, every call with time and length
- [c] New call picker (contacts, search)
- [c] Voice calls: ring, answer, decline, mute, end (built on whatsapp-rust's VoIP support)
- [c] Video calls · screen or window sharing · group calls (up to 32) · call links (create, join, waiting room) · raise hand, reactions, add people. All screens seen with drawn pictures; real calls need your account
- [x] Calls you made on the phone show in the list too (73 came in from the live account on 2026-12-22). Calls you received show only if Kestrel gets the ring itself: the phone sent none of those

- [x] A call opens in its own window (keep on top, full screen, any size) and WhatsApp stays usable; a bar in the main window shows the call, with mute and hang up
- [x] Call devices: camera, microphone and speakers as three short rows that open one at a time and scroll, never taller than the window

## 5. Status tab
- [x] List pane: My status, recent updates, viewer with progress bars, reply, text status
- [x] Like WhatsApp: "My status" pinned on top (photo, green "+", "Click to add status update"), then Recent, Viewed and Muted sections
- [x] Rings split into one arc per update: green until you open it, grey after (remembered between runs); opening someone starts at their first unseen update
- [x] Header "+" (Photos & videos / Text) and ⋮ (Status privacy) · times read "Yesterday 21:43"
- [x] Hebrew: viewer header, progress bars and tap-to-go-back mirrored
- [c] Post a photo/video status · mute someone's status · new-update dot on the rail
- [c] Status privacy: posts follow the phone's setting (My contacts / except… / only share with…); shown in Settings → Privacy (fixed: Kestrel used to send to all saved contacts)
- [c] React to a status
- [c] My own status: "👁 N views", click for who viewed it and when (from their read receipts, kept from now on)
- [c] Change status privacy from Kestrel (Status ⋮ or Settings → Privacy → Change): My contacts / except… / only share with…, with a people picker. It starts from the phone's own setting, so close-friends and custom lists stay; it refuses if that hasn't synced or if the phone uses close friends / a custom list. Seen on screen; saving needs your account

## 6. Channels tab
- [x] List pane like the Chats list: picture, name, ✔ verified, last update, unread, muted; search; + (Create channel / Find channels); right-click (mute, copy link, unfollow)
- [c] Follower counts and pictures (fetched in the background, every 10 min)
- [x] Content pane: updates as real chat bubbles (photos, videos, links, formatting), date dividers, reactions pill (top 3 + count, click to react), views 👁, forward
- [c] Header subtitle with followers · ⋮ (Channel info, Mute, Copy link, Close, Unfollow)
- [c] Channel info panel: picture, followers, Mute / Share / Search, description, created, link, privacy note, Unfollow
- [x] Footer: Follow (if not following) · "You're following this channel" · admins can post text
- [c] Find a channel by link · create a channel
- [x] Admin posting: text and polls (poll button beside "Write an update") · [c] posting needs your account · [-] photos: channel media is uploaded unencrypted on its own path, which whatsapp-rust doesn't offer
- [x] Channels you run: edit name, description and photo, see followers, edit or delete an update, delete the channel · [c] the actions need your account
- [-] Channel directory (explore by category): whatsapp-rust has no API for it; find a channel by its link instead

## 7. Communities tab
- [x] List pane: New community row; each community with a square picture, its Announcements group and the groups you're in, "View all"
- [c] A group opened here stays inside the tab (the chat shows on the right)
- [x] Community home: picture, name, group and member counts, Add groups, "Groups you're in", other groups
- [x] "Groups you're in" comes from WhatsApp's own list of your groups (before, a Chats filter or an archived group could show a joined group as "Join")
- [c] Create a community · add groups
- [c] Join the community's other groups (or send a request when admins approve members) · members list
- [x] Community settings on the community home (admins only): only admins edit info / only admins add members · Invite link · Exit community (everyone) · Deactivate community (owner), each asks first · [c] the actions need your account

## 8. Settings
- [x] List pane like WhatsApp: profile card on top, search box, sections with icons and a one-line summary, Log out at the bottom
- [x] Profile: photo, name, about, phone
- [x] About: ready-made lines, an emoji and how long it shows · [c] saving (fixed: Kestrel used an old request that phones ignore)
- [x] Video & voice: camera, microphone and speakers
- [c] Account: linked device, unlink, refresh names from WhatsApp (fixed: a refresh replays old "clear chat" actions, and Kestrel used to delete newer messages with them)
- [x] Account: "Show security notifications on this computer" (hides "security code changed" notices when off) · [-] request account info (WhatsApp offers it only on the phone)
- [x] Privacy: last seen & online, photo, about, groups, read receipts, calls, blocked contacts · [c] app lock
- [c] Privacy: default message timer · status privacy (shown; change it on the phone)
- [x] Chats: theme, colours, Enter is send, large emoji, typing, keep archived
- [x] Chats: wallpaper (solid colours), link previews while typing · Kestrel: "Sharper text" (letters fitted to whole pixels; on by default)
- [x] Chats: spell check (Windows' spell checker, English and Hebrew) · replace text with emoji
- [x] Notifications: messages, groups, previews, while away · [x] reactions
- [x] Notifications: sound on/off
- [c] Notifications: call ringtone (Classic, Chime, Pulse, Soft, Silent; click one to hear it), plays on a real incoming call
- [x] Storage and data: auto-download, upload quality (Standard/HD), media size, open folder
- [x] AI · Language (English / עברית, independent of the phone) · Keyboard shortcuts · Help

## 9. Keyboard shortcuts
- [x] Ctrl K · Ctrl Tab / Ctrl Shift Tab · Ctrl Alt N · Ctrl Alt Shift N · Ctrl Alt Shift A/P/M/U · Ctrl Alt Backspace · Ctrl Alt Shift F · Ctrl Alt , · Ctrl Alt P · Esc · Ctrl B / Ctrl I
- [x] Ctrl Alt E (emoji) · [c] Ctrl Alt G (GIF) · Ctrl Alt S (sticker) · Ctrl Alt L (lock)

## 10. Kestrel-only (better than WhatsApp)
- [x] Language and direction independent of the phone
- [x] Claude: summarize a chat, catch up on unread, suggest replies, translate, rewrite the draft
- [x] Auto-replies: away message, keywords, AI replies (scope, hours, cooldown)
- [x] Scheduled messages
- [x] No notification flood after the PC wakes
- [x] Notifications, ringing and reminders go on while the window is minimised
- [x] One Kestrel at a time per data folder: opening it again brings the open window forward
- [x] MCP + REST + WebSocket + webhooks for AI agents
- [x] Flows (a visual builder), message boxes, quick replies, board, private notes and follow-up reminders: the ideas behind respond.io, WATI and the CRM extensions for WhatsApp Web
- [x] Can keep running next to the clock when the window is closed (off by default; Settings → Notifications) · unread count on the taskbar button
- [x] 75 agent tools (was 10), the same over MCP and REST (`GET /api/tools`, `POST /api/tools/<name>`), each marked read / send / destructive
- [c] Agent modes enforced on every tool: read-only can't send; "Approve sends" queues text (replies too) for you and refuses anything else; delete/leave/block need full control
- [x] AI → Always on: connect to your own server, link it, choose where flows run, its approvals show here too; and Kestrel in a browser on this PC · [c] making, updating and deleting a server on Fly.io (tested against a pretend Fly.io; needs a real account)
- [x] A lost or damaged flows file on the PC or the server never deletes the other side's flows

## 11. Kestrel in a browser (`web/`, on your server or this PC)
Checked on screen with made-up data and no WhatsApp connection, so `[c]` here mostly means "sending it needs a live account".
- [x] Sign in · first set-up with the code from the log · [c] linking WhatsApp with a QR or a code for the phone
- [x] Rail with badges (a bar at the bottom on a phone), English and Hebrew, light and dark, wallpaper, phone layout
- [x] Chats: search (chats, people, messages), All · Unread · Favorites · Groups · Needs reply · your own lists, archived, the whole right-click menu, new chat, new group, new contact · [c] picking several chats
- [x] Locked chats: closed until you type the page's password, and closed again after 10 minutes; nothing else on the page mentions them
- [x] Conversation: older messages, day lines, unread line, ticks, quotes, reactions, edited, forwarded, deleted, links and *formatting*, big emoji, albums, voice messages, files, stickers, polls, events, message boxes
- [x] A message's menu, message info, picking several, search in a chat and going to a day
- [x] Message box: `/` quick replies, mentions, emoji, formatting, drafts · polls, events, scheduling, message boxes · [c] sending, editing, deleting, reacting, starring, GIFs, new stickers, voice messages, camera, contact, location, link previews
- [x] Photos: viewer with zoom and turning, and before sending: crop, turn, draw, text, HD, captions, several files
- [x] Contact and group info: media, starred, notifications, disappearing messages, lock, block, report · [c] members and admins, invite link, group settings, requests to join, groups in common
- [x] Status: updates by person, viewing with replies and reactions · [c] posting text, photos and videos, status privacy
- [x] Channels: list, posts · [c] finding, following, creating, posting, reactions and views
- [c] Communities: list, home, new community
- [x] Calls: the list and a person's calls · [c] call links
- [-] Talking and video calls: in Kestrel for Windows, or on the phone
- [x] Starred messages
- [x] AI: flow editor with try-out and templates, quick replies with files, message boxes, board and reminders, auto-replies, scheduled, Claude key and model, always on · [c] what Claude writes (needs a key)
- [x] Agents: approvals, mode and send limit, address and token, webhooks, activity
- [x] Settings: profile, sign-ins and password, privacy and blocked contacts, chats, notifications, storage, AI, language, shortcuts, help · [c] changing the ones kept in your WhatsApp account
