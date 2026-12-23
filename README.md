# Klonkt

Your own, **self-hosted** corner of the web — for your story, your visuals and
your sound. Built on **Node + SQLite + htmx**: lightweight, server-rendered, and
yours. No algorithm, no ads, no platform sitting in between.

## What it does

- **Solo** — one personal site, entirely yours, on your own domain.
- **Blog & photos** — posts with cover, tags, timeline or grid.
- **Host your own music** — built-in audio player with tracks, albums and playlists.
- **Fediverse-native** — your posts federate over **ActivityPub**: people follow,
  like, boost and reply from Mastodon (or another Klonkt). You can follow accounts,
  see a home timeline, and reply/like back — Klonkt is a full fediverse client.
- **Grow**: newsletter, download-for-email, EPK/press kit, link-in-bio,
  show calendar, and **cookie-free statistics**.
- **Paid posts** — put a post behind your **own Patreon**. Supporters unlock it
  with a **passkey**: no account on your site, no cookie, and a patron's identity
  (name/email) is never stored — only a pseudonymous, expiring entitlement. You
  connect your Patreon once in the admin and pick a minimum amount per post.
- **Circles** — a curated feed of the makers you choose: feature accounts (other Klonkt
  sites, Mastodon, PeerTube — any fediverse server) and their public posts appear in your
  Circle. Decentralized, no central platform — built on ActivityPub.
- **Push notifications** — a browser/PWA notification for new followers, replies,
  mentions, likes, boosts and private messages, even with the site closed.
  Self-hosted Web Push (VAPID): payloads are encrypted end-to-end to your
  browser, and private messages never carry their text in the push.
- **Themes & languages** — multiple palettes (light + dark), interface in EN/NL/DE.
- **Installable (PWA)**, **privacy-first** (self-hosted fonts, no tracking).

### Lite mode (no audio)

Set `KLONKT_AUDIO=off` in `.env` to disable the entire audio/music feature.
Klonkt then runs as a lightweight **blog/photo/EPK/links site without ffmpeg** —
ideal for minimal hosting. Circles and external embeds
(YouTube/SoundCloud/Spotify) keep working.

It's **fully reversible**: set `KLONKT_AUDIO` back to `on` (or remove the line)
and restart — no reinstall. The flag only toggles the audio routes/UI; the
database tables are never dropped, so any tracks you had are preserved.

## Self-hosting

Klonkt is a **Node app** — run it on a **VPS, in Docker, or on a Node hosting
platform (PaaS)**. **Not** on classic shared PHP hosting. The database (SQLite)
creates itself on first start.

> **Requires [Node.js](https://nodejs.org/) 20 or newer.** The one-command VPS
> installer includes Node 20 and the Docker image includes Node 24 LTS. Only a
> manual install needs you to provide Node.js.

### Option A — One-command VPS installer (recommended)

**Good if:** you have (or just rented) a fresh, empty Debian/Ubuntu VPS and want
the easiest path. This single line does everything — installs Node 20, sets up
Caddy for automatic HTTPS, runs Klonkt as a background service that auto-restarts
on reboot, and adds an update command. It's coexistence-safe (if the server
already runs something it picks a free port and skips Caddy), but a clean VPS is
simplest. Point your domain's DNS (A + AAAA records) at the server first, then run
as root:

```bash
curl -fsSL https://klonkt.com/install.sh | sudo bash -s -- --domain yourdomain.com
```

The installer ends with a link to create your admin account. It carries a
[setup code](#the-setup-code), so nobody else can claim your site first. Update
anytime with `klonkt-update`.

Updates track the **`stable`** branch — it only advances to a version that's been verified,
so `klonkt-update` never pulls work-in-progress. Want the bleeding edge instead? Install with
`--branch main` (or set `KLONKT_BRANCH=main`).

### Option B — Docker

Both deployments use the same image, with Node.js 24 LTS, ffmpeg and cwebp
included. Run the commands from the Klonkt checkout with Docker Compose v2 or
newer.

**Stand-alone Klonkt**

```bash
git clone https://github.com/roboburr/klonkt.git
cd klonkt
cp .env.example .env
docker compose up -d --build --wait
```

**Klonkt-PAP**

```bash
cp .env.pap.example .env.pap
docker compose -f docker-compose.pap.yml up -d --build --wait
```

Stand-alone Klonkt listens on host port `3000` and uses the `klonkt-data`
volume. PAP listens on `3001` and uses the `klonkt-pap-data` volume. You can
run both on the same host. If a port is taken, set `KLONKT_HOST_PORT` or
`KLONKT_PAP_HOST_PORT` in your shell before running Compose. Each instance
generates its own session secret on first boot.

To put an instance into service, set `PUBLIC_BASE_URL` in its env file to its
own HTTPS hostname. Point a [reverse proxy](#https-docker--bare-node) at the
corresponding loopback port and create the first administrator with the link in
the log: `docker compose logs klonkt | grep auth/register` (see
[the setup code](#the-setup-code)). Browser sign-in in production uses secure cookies and needs
HTTPS. Use PAP's own hostname before creating accounts so its ActivityPub actor
URLs stay stable.

To update, pull the new source and rerun the `up` command for each deployment
you use. The named volume holds SQLite, media and generated secrets. Stop the
deployment before taking a filesystem copy of the volume so SQLite and uploads
stay consistent. Compose keeps the volume when recreating the container.

### The setup code

Until the first account exists, `/auth/register` asks for a setup code. A new
site's certificate is public within seconds and bots watch for those, so
without it a stranger could become the owner before you. At every start without
an account, Klonkt writes the code to its log as a ready-made link:

```
🔐 No account yet. Create the administrator with this link:
   https://yourdomain.com/auth/register?code=7K2M-9QXD-4TRW
```

It is also in `.setup-code` next to the database, readable only by the user
Klonkt runs as. On a server set up with the installer,
`sudo bash /opt/klonkt/scripts/klonkt-setup-link.sh <slug>` prints the link again. The code stops working once the account exists. For an
unattended install, choose it yourself with `KLONKT_SETUP_CODE` (at least 8
letters or digits).

### Option C — manual (Node 20+), step by step

**Good if:** you want full control, are adding Klonkt to a server you already
manage, or just want to test it locally.

**1. Get the code & install dependencies**

```bash
git clone https://github.com/roboburr/klonkt.git
cd klonkt
npm ci
```

**2. Create your config.** `SESSION_SECRET` (the key that signs login cookies) is
auto-generated on first start, so this works as-is. For production, set
`PUBLIC_BASE_URL` to your site address (e.g. `https://yourdomain.com`) so email &
login links are correct:

```bash
cp .env.example .env
nano .env          # optional: PUBLIC_BASE_URL, plus SMTP if you want it
```

**3. Start it** — the SQLite database is created automatically on first start:

```bash
npm start          # runs on http://localhost:3000
```

Just testing locally? Stop here and open `http://localhost:3000`.

**4. Keep it running** across crashes and reboots (easiest is pm2):

```bash
npm install -g pm2
pm2 start src/server.js --name klonkt
pm2 save && pm2 startup     # run the one command it prints, once
```

**5. Add HTTPS** with a reverse proxy in front. With Caddy (automatic
certificates), put this in `/etc/caddy/Caddyfile` and reload Caddy:

```caddy
yourdomain.com {
    reverse_proxy localhost:3000
}
```

By default the app binds to `127.0.0.1` (via `HOST` in `.env`), so only your
reverse proxy can reach it — not the open internet. Local testing on the same
machine (`localhost:3000`) still works. Only set `HOST=0.0.0.0` if you need direct
external access without a proxy (then open the port in your firewall and add HTTPS
yourself).

(`cwebp` is optional — `apt install webp` — for WebP image conversion.)

### HTTPS (Docker / bare Node)

Put a reverse proxy in front of the app. With **Caddy** (automatic Let's Encrypt):

```caddy
yourdomain.com {
    reverse_proxy localhost:3000
    encode gzip zstd
}
```

(The VPS installer sets up Caddy + HTTPS for you already.)

### First run

Open your site → you get the **setup wizard**: pick your language, name your site
and create your admin. The **first user automatically becomes the administrator**;
registration then closes. Lost your password?
`npm run reset-admin` (Docker: `docker compose exec klonkt npm run reset-admin`).

### Klonkt-PAP (ActivityPub and web administration)

For containers, see [Option B](#option-b--docker). To run PAP directly with Node.js:

```bash
npm run start:pap
```

Open `http://localhost:3001` to create the first administrator. Members can
enroll from the login page during Shaer's OAuth flow. While approval is pending,
members see a starter feed of the instance's public posts and can follow actors.
Approval replaces the starter feed with their personal feed and enables posting
in the existing session. Review applications under **Management → Account review queue**.
Set `PAP_ENROLLMENT=off` in
`.env.pap` to restrict account creation to administrators.

In **User list**, administrators can grant post moderator access to approved
members. Moderators can review flagged local posts, apply a content warning,
hide a post from feeds and ActivityPub, or delete it. PAP sends moderation
updates to known followers. Media files are managed separately from posts.

In **Community**, administrators can set the public sign-in page's graphic,
description, and rules. Each field is optional.

**Account** holds the Actor profile, photo, aliases, follow approvals,
connected apps, and migration. Members can import or export their following
list as a CSV and announce a Move after adding the old Actor as an alias at
the destination. Public posts and media are available through ActivityPub.

PAP reads `.env.pap` and defaults to `./storage/pap` for its database and media.
For federation, give PAP its own HTTPS hostname in `PUBLIC_BASE_URL` and point
the reverse proxy at port 3001. Use dedicated database and media paths if you
override the defaults.

To reset a PAP user's password from the server terminal, pass their local
username or registered email. The command prints a generated password.

```bash
npm run reset-user -- alice
```

For a shared systemd installation, add `--instance <slug>` before the username.
For Docker, run the command in the PAP container.

```bash
docker compose -f docker-compose.pap.yml exec klonkt-pap npm run reset-user -- alice
```

## Configuration (`.env`)

| Variable | Required | What |
|---|---|---|
| `SESSION_SECRET` | auto | Signs login sessions. Leave empty to auto-generate (`storage/.session-secret`), or set a random ≥32-char string. |
| `PUBLIC_BASE_URL` | ✅ | Canonical URL (e.g. `https://yourdomain.com`) |
| `PAID_SECRET` | auto | Encrypts the stored Patreon secrets for **paid posts**. Leave empty to auto-generate on first use (`storage/.paid-secret`), or set your own ≥16-char string. |
| `VAPID_PUBLIC_KEY` / `VAPID_PRIVATE_KEY` / `VAPID_SUBJECT` | auto | Identify this server to browser push services (**push notifications**). Leave empty to auto-generate on first use (`storage/.vapid`). |
| `SMTP_HOST` / `_PORT` / `_USER` / `_PASS` / `_FROM` | — | Email for password reset + newsletter |
| `KLONKT_DEFAULT_LANG` | — | Default language for visitors (`en`/`nl`/`de`) |
| `KLONKT_AUDIO` | — | `off` = lite mode (no audio/ffmpeg) |
| `KLONKT_PREMIUM_ENABLED` | — | `on` (default) enables the Patreon-unlocked extras (incl. paid posts) |
| `HSTS_STRICT` | — | `1` = stricter HTTPS header (`includeSubDomains` + `preload`). Only set this if Klonkt owns the **whole** domain and all its subdomains are HTTPS — it forces every subdomain to HTTPS and can bake your domain into browsers near-permanently. Leave unset otherwise; the default is already safe. |

### Auto-generated secrets & backups

You never have to hand-edit the env for these: Klonkt generates them on first use
and keeps them stable across restarts and updates.

- `SESSION_SECRET` → `storage/.session-secret` (signs login sessions)
- `PAID_SECRET` → `storage/.paid-secret` (encrypts the stored Patreon secrets for
  paid posts)
- `VAPID_*` → `storage/.vapid` (identifies this server to browser push services;
  regenerating it would silently break every existing push subscription)

The paid-posts key lives **outside** the database on purpose: encrypting the
Patreon secrets would be pointless if the key sat in the same file a database
dump would leak. Set either variable in `.env` to override the generated one.

**Back up the whole `storage/` directory** (database, media *and* these key
files). Restoring the database without `storage/.paid-secret` leaves the stored
Patreon secrets unreadable — you'd have to reconnect Patreon. Restoring without
`storage/.vapid` breaks push subscriptions — every device would have to re-enable
notifications.

## Stack

- **Runtime:** Node 20+
- **Web:** Express + Helmet + express-session
- **DB:** better-sqlite3 (WAL), self-migrating on boot
- **Templates:** EJS (server-rendered) + **htmx 1.9** (vendored, no build step)
- **Audio:** ffmpeg-static (bundled)
- **Fediverse / Circles:** ActivityPub (HTTP Signatures) — federates with Mastodon, PeerTube and other Klonkt sites. See [FEDERATION.md](FEDERATION.md) for the supported activities and FEPs.
- **Fonts:** self-hosted variable woff2 (Fraunces / Plus Jakarta Sans)

## Project structure

```
src/
├── server.js          # Express bootstrap + route mounting
├── config/            # database, mailer, feature flags
├── db/migrations/     # SQLite schema (001-init.sql)
├── middleware/        # site resolving, auth, render (htmx-aware)
├── routes/            # per-resource Express routers (posts, auth, admin-*, circle, …)
├── services/          # domain logic (federation, stats, mailer, permissions, …)
├── views/             # shell.ejs + partials/ + pages/  (EJS)
└── assets/            # css/ (palette tokens + components), js/ (htmx, player), fonts/
```

## License

**AGPL-3.0-or-later** — see [LICENSE](LICENSE). Klonkt is free software: you may
use, study, modify and distribute it. The AGPL does require that a modified
version you offer as a network service makes its source code available to the
users of that service. Made by robo.burr (Robin Genis) ·
<https://klonkt.com>

## Acknowledgements

Klonkt stands on a lot of open-source work — Node.js, FFmpeg, SQLite, libwebp, resvg, htmx, EJS and
more, plus the Fraunces, Plus Jakarta Sans and Literata fonts. See
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) for the full list and their licences. Thank you to
everyone who made them.
