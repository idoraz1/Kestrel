# Security

Only the [latest release](https://github.com/idoraz1/Kestrel/releases/latest) gets fixes.

**Found a problem?** Please [report it privately](https://github.com/idoraz1/Kestrel/security/advisories/new) and not in a public issue. Don't include real messages, numbers or session files.

What matters most here:

- **The agent API** listens on `127.0.0.1` only and needs the random token from **Agents & MCP**. Any program that has the token can use your WhatsApp within the agent mode you chose. "New token" locks out everyone who had the old one.
- **`%APPDATA%\Kestrel`** holds your linked session, your messages, the agent token and your Claude API key, if you entered one. They are not encrypted, so any program running as you can read them. The app lock hides the window; it doesn't encrypt the files.
- **Updates** come only from this repository's releases over HTTPS. An installer whose SHA-256 doesn't match the release's `SHA256SUMS.txt` is deleted and never run. Kestrel isn't code-signed yet.

If you lose a computer with Kestrel on it, open WhatsApp on your phone → **Linked devices** and log Kestrel out.
