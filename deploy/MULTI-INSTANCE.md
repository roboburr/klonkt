# Running several Klonkts on one server

One copy of the code, one directory of data per site. Adding a site is a
directory and an `.env` file; updating is one command for all of them.

```
/opt/klonkt/                  the code. Shared. Replaceable. No user data.
/var/lib/klonkt/<slug>/       one instance: its .env, database, uploads.
    .env
    database.sqlite
    media/
    audio/
```

A *slug* is just a short name for an instance: `boiert`, `blog`, `label`. It is
the directory name under `/var/lib/klonkt` and the systemd instance name
(`klonkt@boiert`). It never appears in a URL.

New installs get this layout on their own; the installer derives the slug from
the domain (`boiert.eu` becomes `boiert`) unless you set `KLONKT_SLUG`. Servers
installed before this existed keep their old layout untouched until you convert
them, which is the section below.

## Why the split

When the database and uploads sit inside the checkout, the code directory holds
live user data. That has three consequences you feel sooner or later:

- **Updates get risky.** Anything that cleans up the checkout can reach your
  uploads. Deleting and re-cloning the code becomes impossible.
- **Backups get vague.** You either back up the code as well or you have to pick
  the data out from between it.
- **A second site needs a second copy of everything**, including `node_modules`,
  and every copy has to be updated separately.

After the split the checkout is disposable: throw it away, clone it again, and
every instance still has its data. Backing up `/var/lib/klonkt/<slug>` backs up
the whole instance, configuration included.

## Who owns what

The sites run as the unprivileged `klonkt` system user. The code belongs to a
second one, `klonkt-deploy`, so a site can read what it runs but never change
it. Both are created by the installer and cannot log in.

| Path | Owner | Mode | Written by |
|---|---|---|---|
| `/opt/klonkt` | `klonkt-deploy` | `0755` | `klonkt-update`, never the running app |
| `/var/lib/klonkt/<slug>` | `klonkt` | `0750` | the app |
| `/var/lib/klonkt/<slug>/.env` | `klonkt` | `0600` | you |

Root is needed to install the systemd unit, create the directory and edit the
web server config. The application itself never runs as root, and neither do
git and npm: `klonkt-update` runs them as `klonkt-deploy`. Pulling by hand
goes the same way, `runuser -u klonkt-deploy -- git -C /opt/klonkt pull`; a
plain `git pull` as root is refused, because the checkout is not root's.

The service unit narrows this further:

```ini
ProtectSystem=strict
ReadWritePaths=/var/lib/klonkt/%i
TemporaryFileSystem=/var/lib/klonkt:ro
BindPaths=/var/lib/klonkt/%i
```

The whole filesystem is read-only to the process except its own data directory.
And because all instances share one user, the data root itself is replaced by
an empty directory with only this instance's own one mounted into it: an
instance cannot write into the code, and cannot even see another instance's
database or `.env`, even if something inside the application goes wrong. The
rest of the unit closes what a web app never needs (capabilities, devices,
kernel settings, other processes, privileged system calls).

## Migrating an existing install

For a server that was installed the single site way, with everything under
`/opt/klonkt`. Update the code first: the split needs a build where every media
subdirectory follows `MEDIA_PATH`, and the script refuses to run on anything
older.

```bash
klonkt-update
sudo bash /opt/klonkt/scripts/klonkt-migrate-data.sh <slug> --dry-run
sudo bash /opt/klonkt/scripts/klonkt-migrate-data.sh <slug>
```

Pick a slug that describes the site, for example `boiert` for boiert.eu. The
script stops the service (so SQLite writes out its log), moves `storage/` and
`.env` to `/var/lib/klonkt/<slug>/`, rewrites the three data paths, installs the
systemd template, and switches from `klonkt.service` to `klonkt@<slug>`.

Your web server config does not change. The instance keeps the same port,
because the port comes from the same `.env`.

**The old unit is moved aside, not deleted.** It ends up next to its old place
as `klonkt.service.retired-<timestamp>`. Stopping and disabling is not enough:
`systemctl restart klonkt` starts a disabled unit anyway, which is exactly what
an updater generated before the split does. A resurrected `klonkt.service` no
longer finds its `.env` (that moved with the data), falls back to the built-in
defaults, and writes a fresh empty database into the checkout. Masking does not
work here either, because the unit file sits in `/etc/systemd/system` and
`systemctl mask` refuses while a real file is there.

**Rolling back.** Move the data into `/opt/klonkt/storage`, restore the relative
paths in `.env`, move the retired unit file back to
`/etc/systemd/system/klonkt.service`, then:

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now klonkt
```

## Adding an instance

```bash
sudo bash /opt/klonkt/scripts/klonkt-add-instance.sh blog blog.example.com
```

That creates `/var/lib/klonkt/blog`, writes an `.env` with a fresh random
`SESSION_SECRET` and a free port, starts `klonkt@blog`, and adds a Caddy block
for the domain. Pass a port as a third argument to choose it yourself, or
`--no-caddy` if you run your own proxy.

Point the DNS at the server first, otherwise the certificate cannot be issued.

Doing it by hand comes down to the same four things:

```bash
sudo mkdir -p /var/lib/klonkt/blog
sudo tee /var/lib/klonkt/blog/.env >/dev/null <<'ENV'
NODE_ENV=production
PORT=3001
HOST=127.0.0.1
SESSION_SECRET=<openssl rand -hex 32>
PUBLIC_BASE_URL=https://blog.example.com
DATABASE_PATH=/var/lib/klonkt/blog/database.sqlite
MEDIA_PATH=/var/lib/klonkt/blog/media
AUDIO_PATH=/var/lib/klonkt/blog/audio
ENV
sudo chown -R klonkt:klonkt /var/lib/klonkt/blog
sudo chmod 750 /var/lib/klonkt/blog && sudo chmod 600 /var/lib/klonkt/blog/.env
sudo systemctl enable --now klonkt@blog
```

A new instance has no owner yet, and only you can create its first account: the
page asks for a setup code. `klonkt-add-instance.sh` ends with the link; when
adding one by hand, or to see it again:

```bash
sudo bash /opt/klonkt/scripts/klonkt-setup-link.sh blog
```

Every instance needs its own `PORT` and its own `PUBLIC_BASE_URL`. Give each one
its own `SESSION_SECRET` as well: sharing it would make sessions from one site
valid on another.

The three data paths are the only ones you need. Media subdirectories such as
`media/avatars` and `media/post-images` follow `MEDIA_PATH` on their own.

## Rust release requirement (alpha)

Before Rust becomes the default server on `main` or `stable`, the shared
updater and systemd template must support locally built, versioned releases.
Each instance must be able to select its own release. Instances on the same
revision and toolchain may share one executable and its matching runtime
files, while other instances continue running their own selected release.
The host uses a common build lock to serialize source builds, including
updates targeting different revisions. Each selected instance is switched
and restarted only after the new release has been built and checked.

The Rust branch's build lock is already available in
[`rust/tools/build-release.sh`](../rust/tools/build-release.sh). Integration
with `klonkt-update` and the instance service template is tracked in the
[Rust handover](../docs/rust-rewrite-handover.md).

## Updating them all at once

```bash
sudo klonkt-update
```

**Migrated before August 2026?** Then your `klonkt-update` still restarts the
retired `klonkt.service`: the code updates but the running process never
follows, and after the next update the site can 500 on pages whose template
and route no longer match. Repair it once:

```bash
sudo bash /opt/klonkt/scripts/klonkt-refresh-updater.sh
sudo klonkt-update
```

The migration script does this by itself nowadays.

That updates the shared checkout in `/opt/klonkt` and reconciles dependencies
with its manifests and Node runtime before restarting the instances under
`/var/lib/klonkt`. It also repairs dependencies if the code was already updated
by hand.

Watch one instance while it comes back:

```bash
journalctl -u klonkt@blog -f
```

## Backups

One directory per instance:

```bash
systemctl stop klonkt@blog
tar czf blog-$(date +%F).tar.gz -C /var/lib/klonkt blog
systemctl start klonkt@blog
```

Stopping first keeps the SQLite file consistent. To back up without downtime,
use `sqlite3 database.sqlite ".backup snapshot.db"` and archive the snapshot
together with `media/` and `audio/`.

There is nothing to back up in `/opt/klonkt`: it is a checkout of a public
repository and `klonkt-update` recreates it.

## Removing an instance

```bash
sudo systemctl disable --now klonkt@blog
sudo rm -rf /var/lib/klonkt/blog      # this deletes the site's data
```

Then remove its block from the web server config and reload it.

## Hosting for other people

Everything here is about the machine. The moment an instance belongs to someone
who is not you, there is a second set of questions — what you are holding, what
you owe them, and how they leave. See [HOSTING.md](HOSTING.md).

## Everyday commands

| | |
|---|---|
| `systemctl status klonkt@<slug>` | is it running |
| `journalctl -u klonkt@<slug> -f` | follow the log |
| `systemctl restart klonkt@<slug>` | restart one instance |
| `klonkt-update` | update the code, restart all instances |
| `/etc/update-motd.d/60-klonkt` | the status shown at login: code, sites' memory and disk, upgrades, Docker leftovers |
| `bash /opt/klonkt/scripts/klonkt-motd.sh --install` | refresh that status script after it changed in the code |
| `ls /var/lib/klonkt` | which instances exist |
| `cd /opt/klonkt && npm run reset-admin -- --instance <slug>` | reset a forgotten admin password |
| `cd /opt/klonkt && npm run reset-user -- --instance <slug> <username-or-email>` | reset a named instance user's password |

### Why the password reset needs `--instance`

Every other command here names its instance, and this one is no different — but
the reason is easy to miss, because the app's own help page says only "run
`npm run reset-admin` from the project folder". That advice is written for the
one-instance layout, where the `.env` sits next to the code.

Here it does not. The code is shared and read-only at `/opt/klonkt`; the
configuration lives at `/var/lib/klonkt/<slug>/.env`, and **systemd** reads it
through `EnvironmentFile=`. A script started by hand gets none of that: it looks
for an `.env` beside the code, finds nothing, and is left without
`DATABASE_PATH`. `--instance` reads the same file systemd does.

Without it the script now stops and says which path it wanted, instead of
creating an empty database inside the shared code directory. If your data lives
somewhere other than `/var/lib/klonkt`, set `KLONKT_DATA_ROOT`.
