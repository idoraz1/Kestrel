# Changelog

What's new in Kestrel, for the people who use it. Versions follow [Semantic Versioning](https://semver.org).

## [Unreleased]

New:

- **Kestrel in a browser now has nearly everything the Windows app has.** New there:
  - Status, channels, communities, calls (the list and call links), starred messages, your own lists, and locked chats behind your password
  - The full message box: emoji, stickers, GIFs, formatting, mentions, link previews, polls, events, location, photos from the camera, and editing photos before you send them
  - Chat and group info: media, links and files, members and admins, invite links, group settings, notes and the board
  - The flow editor with its try-out, quick replies with files, message boxes, the board, and auto-reply rules
  - Claude: summaries, catching up, suggested replies, translating and rewriting
  - Settings: profile, privacy, blocked contacts, chat colours and wallpaper, notifications, storage and keyboard shortcuts
- Talking and video calls still need the Windows app or your phone

Fixed:

- With no Claude key, the AI buttons now say where to add one

## [0.2.0] - 2026-12-24

New:

- **Always on:** a small server of your own keeps flows, auto-replies and scheduled messages running while your PC is off. **AI → Always on** makes one in your Fly.io account with a few clicks, or connects to any Linux machine you have. [The guide](docs/SERVER.md) has the choices and what they cost
- **Kestrel in a browser:** your chats, files, voice messages, approvals and flows from any computer or phone, on your server or on this PC, in English and Hebrew
- Kestrel server for Linux (x64 and arm64) and as a Docker image

## [0.1.2] - 2026-12-23

Fixed:

- **"Reply privately" posted your answer in the group.** It now goes to that person's own chat, as it says. Please update before using it
- While Kestrel was minimised it showed no notifications, didn't ring for calls and gave no reminders
- Opening Kestrel when it was already running started a second copy, and the two kept cutting each other off from WhatsApp. Now the open one comes forward

New:

- Double-click a message to reply to it, on the message or anywhere on its line
- Ctrl+Up and Ctrl+Down in the message box choose which message to reply to
- Reply with a voice message, a photo, a file, a sticker or a GIF, and mention people in a reply
- A reply you started stays with its chat, like the text you were writing
- Click the quote above the message box to see that message. After following a quote, the arrow down first takes you back to where you were
- The quote in a private reply opens the group at that message
- Quotes show names instead of numbers
- Selecting messages: Shift+click selects everything in between
- AI agents can answer a message with a file, and mention people in an answer

## [0.1.1] - 2026-12-23

- A new logo: a telephone receiver between braces, for a chat app that programs can talk to

## [0.1.0] - 2026-12-23

The first public version.

- WhatsApp on your desktop in a fast, native window: chats, groups, communities, channels, status, photos, videos, files, voice notes, stickers, polls, and voice and video calls
- English and Hebrew, right to left included
- AI features with your own Claude API key: summaries, suggested replies, translation
- Flows built from blocks, message boxes, quick replies, a board, private notes and reminders
- 75 tools for AI agents over MCP and REST, live events and webhooks, with three permission levels and a send limit
- Updates that download by themselves and install when you say so
