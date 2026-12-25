# Always on: a Kestrel server

Flows, auto-replies and scheduled messages run on your PC, so they stop when it's off or asleep. A small server keeps them running all the time. It also gives you your chats in any browser, on any computer or phone.

The server is Kestrel without a window. It's **yours**: it runs in your own account or on your own machine, and nobody else has access to it. You keep using Kestrel on your PC as before. Flows, rules, notes and settings stay the same on both, and only one of the two answers people.

Needs Kestrel 0.2.0 or newer, on the PC and on the server.

**Good to know first**

- The server is one more **linked device** on your WhatsApp, like WhatsApp Web. It holds your messages and your linked session, so choose a place you trust and a password that's hard to guess.
- Everything in the [warning about unofficial apps](../README.md) counts here too: WhatsApp can ban numbers, above all ones that send many messages or write to people who never wrote to them.

## Which one?

| | Cost | Card needed | Work |
|---|---|---|---|
| [**Fly.io**](#flyio-from-the-app) | about $3.90 a month, covered by the $5 they give each month | yes | a few clicks in Kestrel |
| [**A computer you have**](#a-computer-you-have) (Raspberry Pi, old laptop) | electricity | no | about 15 minutes |
| [**Google Cloud**](#a-free-machine-in-the-cloud) | free within their limits | yes | about 30 minutes |

Prices are from December 2026. Look at the provider's page before you start: free offers change.

Free offers that put a program to sleep when nobody visits it (Render's, for example) don't work, because Kestrel has to stay connected to hear WhatsApp.

## Fly.io, from the app

In Kestrel on your PC: **AI → Always on → Make a server on Fly.io**.

1. Make a Fly.io account and add a card. Their free plan gives $5 of use each month.
2. Make an **organization token** on [fly.io/tokens](https://fly.io/tokens) and paste it into Kestrel. Kestrel uses it for this one job and doesn't keep it.
3. Keep the password it shows, or write your own.
4. Choose where it should be, and click **Make my server**. It takes a minute or two.
5. Scan the QR code it shows with your phone (**WhatsApp → Linked devices → Link a device**).
6. Under **Where flows, auto-replies and scheduled messages run**, choose **On the server**.

> If you use more than $5 in a month, Fly.io charges for that *whole* month, not only for the part above $5. One Kestrel server stays below it. Other apps in the same account count too.

## A computer you have

Any 64-bit Linux works, on a PC (x64) or a Raspberry Pi 3 or newer (arm64). It needs about 200 MB of memory.

### With Docker

Save [`compose.yaml`](../server/compose.yaml), change `TZ` to your time zone, and in that folder run:

```bash
docker compose up -d
docker compose logs      # shows the setup code
```

### Without Docker

Download `Kestrel-x.y.z-Server-Linux-x64.tar.gz` (or `-arm64`) from the [latest release](https://github.com/idoraz1/Kestrel/releases/latest), then:

```bash
mkdir kestrel && tar -xzf Kestrel-*-Server-Linux-*.tar.gz -C kestrel && cd kestrel
sudo install -m755 kestrel /usr/local/bin/kestrel
sudo cp kestrel.service /etc/systemd/system/
sudo systemctl enable --now kestrel
sudo journalctl -u kestrel      # shows the setup code
```

### Reach it from outside

Both ways above listen only on the machine itself. **Don't open port 7777 to the internet**: it has no encryption of its own. Put something with HTTPS in front of it. The easiest is [Tailscale](https://tailscale.com), free for personal use:

1. Install Tailscale on the server, on your PC and on your phone, and sign in with the same account.
2. On the server, run `sudo tailscale serve --bg 7777`. It prints an address like `https://my-pi.tail1234.ts.net`. Only your own devices can open it.

If you have a domain, [Caddy](https://caddyserver.com) does it with one line: `caddy reverse-proxy --from kestrel.example.com --to 127.0.0.1:7777`.

### Connect Kestrel to it

1. Open the address in a browser. Type the setup code from the log and choose a password. You can also skip this and do it from Kestrel in the next step.
2. In Kestrel on your PC: **AI → Always on → Use a server you already have**. Enter the address, the password, and the setup code if you haven't used it yet.
3. Scan the QR code, then choose **On the server**.

## A free machine in the cloud

**Google Cloud** has one small machine that stays free (`e2-micro`, 30 GB standard disk, only in `us-west1`, `us-central1` or `us-east1`). They want a card, and charge for anything beyond [the free limits](https://docs.cloud.google.com/free/docs/free-cloud-features). Make one with Debian 12, connect to it with SSH, and follow [Without Docker](#without-docker) and [Reach it from outside](#reach-it-from-outside).

**Oracle Cloud** also has free machines, but it may take back ones that do little, and a Kestrel server does very little.

**Railway** has a free plan too, but its rules forbid bots that break the terms of another service. An unofficial WhatsApp app may count as one, so I don't suggest it.

## Using it

- **On your PC** you change flows, rules and notes in Kestrel as always. The server gets them within seconds. Messages that wait for your approval show up in both.
- **In a browser** open the server's address: it has what the Windows app has, including status, channels, communities, the flow editor and your settings. On a phone, choose *Add to Home Screen* to have it like an app. Only talking and video calls need Kestrel for Windows or your phone.
- **Locked chats** ask for the page's password before they show, and close again after 10 minutes.
- **AI agents** can connect to the server the same way as to your PC: the page under **Agents** has its address and token. They follow the mode you chose there.
- **Claude replies** in flows need an API key. The server gets yours only if you turn on *Let the server use my Claude key*, or enter one on its page.

If the server can't be reached, your PC doesn't take over by itself, because then both might answer. The **Always on** tab says so and lets you decide.

## Updating

Kestrel on your PC tells you which version the server has. Update both together.

- **Fly.io:** **AI → Always on → Update the server** (it asks for a token again).
- **Docker:** `docker compose pull && docker compose up -d`
- **Without Docker:** download the new file, run the `sudo install` line again, then `sudo systemctl restart kestrel`.

## Stopping

**AI → Always on → Disconnect** brings the flows back to your PC. Then delete the server (for Fly.io there's a button), and log it out on your phone under **Linked devices**.

## Settings

| Variable | Meaning |
|---|---|
| `TZ` | Your time zone, like `Asia/Jerusalem`. Kestrel on your PC also sends it. |
| `KESTREL_DATA` | Folder for everything it keeps. In Docker: `/data`. |
| `KESTREL_LISTEN` | Address to listen on. Default: `0.0.0.0:7777`. |
| `PORT` | Only the port of that address. |
| `KESTREL_PASSWORD` | Password for the page, at least 10 characters. Without it, a setup code is printed in the log. |

**Forgot the password?** Delete `web.json` in its data folder and restart it. Every browser is signed out, and the log shows a new setup code. On Fly.io it's simpler to delete the server and make a new one: your flows are also on your PC.

To build it yourself: `cargo build --release --no-default-features --features server` (Rust, a C compiler and CMake).
