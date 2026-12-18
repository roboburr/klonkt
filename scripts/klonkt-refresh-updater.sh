#!/usr/bin/env bash
#
# (Re)write /usr/local/bin/klonkt-update so it matches how this server runs.
#
# Why this exists: the updater is generated once at install time. A server
# that later migrated to the split layout (klonkt@<slug> units) kept its old
# updater, which still restarts the retired klonkt.service. Result: the code
# on disk updates, the restart quietly fails, and the old process keeps
# serving — half old routes, half new templates, which is how you get a 500
# on one page and nothing in the logs that says why.
#
# Idempotent; safe to run any time:
#
#     sudo bash /opt/klonkt/scripts/klonkt-refresh-updater.sh
#
set -euo pipefail

KLONKT_DIR="${KLONKT_DIR:-/opt/klonkt}"
KLONKT_USER="${KLONKT_USER:-klonkt}"
DATA_ROOT="${KLONKT_DATA_ROOT:-/var/lib/klonkt}"
# Wie de code bezit, doet git en npm. Sinds 14-12-2026 is dat een eigen
# gebruiker (klonkt-deploy), zodat de draaiende app zijn eigen code niet kan
# schrijven; een oudere installatie heeft hier nog de app-gebruiker zelf.
CODE_USER="${KLONKT_DEPLOY_USER:-$(stat -c %U "$KLONKT_DIR" 2>/dev/null || stat -f %Su "$KLONKT_DIR" 2>/dev/null || echo "$KLONKT_USER")}"
as_code_now() {
  if [ "$(id -u)" = 0 ]; then runuser -u "$CODE_USER" -- "$@"; else "$@"; fi
}
# Lees de branch als eigenaar van de checkout, ook bij een aanroep met sudo.
BRANCH="${KLONKT_BRANCH:-}"
[ -n "$BRANCH" ] || BRANCH=$(as_code_now git -C "$KLONKT_DIR" symbolic-ref --quiet --short HEAD 2>/dev/null || echo stable)
# Haal op waar de branch zelf vandaan komt (git branch -u pruts/main), anders origin.
REMOTE="${KLONKT_REMOTE:-}"
if [ -z "$REMOTE" ]; then
  REMOTE=$(as_code_now git -C "$KLONKT_DIR" rev-parse --abbrev-ref "$BRANCH@{upstream}" 2>/dev/null || true)
  REMOTE=${REMOTE%%/*}
  [ -n "$REMOTE" ] || REMOTE=origin
fi

write_updater() {
  printf '#!/usr/bin/env bash\nset -euo pipefail\n'
  printf 'D=%q\nCODE_USER=%q\nBRANCH=%q\nREMOTE=%q\nDATA_ROOT=%q\n' "$KLONKT_DIR" "$CODE_USER" "$BRANCH" "$REMOTE" "$DATA_ROOT"
  cat <<'EOF'

# Alles in de checkout gebeurt als zijn eigenaar, nooit als root: npm draait
# install-scripts van packages, en git weigert een map van een ander.
as_app() { runuser -u "$CODE_USER" -- "$@"; }
git_app() { as_app git -C "$D" "$@"; }
CODE_HOME=$(getent passwd "$CODE_USER" 2>/dev/null | cut -d: -f6 || true)
[ -n "$CODE_HOME" ] || CODE_HOME=$D

# Hetzelfde slot voor alle processen die deze checkout bijwerken, ook na een
# vervanging van het gegenereerde script.
exec 9<"$D"
flock -n 9 || { echo "A Klonkt update is already running." >&2; exit 1; }

previous=$(git_app rev-parse HEAD)
git_dir=$(git_app rev-parse --absolute-git-dir)
if [ "$(git_app rev-parse --is-shallow-repository)" = true ]; then
  echo "Deepening the checkout once so updates can be rolled back..."
  git_app fetch --unshallow "$REMOTE" "$BRANCH" || true
fi
git_app fetch "$REMOTE" "$BRANCH"
target=$(git_app rev-parse FETCH_HEAD)

# De lockfile op schijf zegt niets over de geïnstalleerde packages als iemand
# al git pull heeft gedaan of als een eerdere npm ci is afgebroken.
dependency_id=$(
  {
    git_app rev-parse "$target:package.json" "$target:package-lock.json"
    git_app ls-tree "$target" -- .npmrc
    as_app node -p '[process.version, process.platform, process.arch, process.versions.modules].join(" ")'
  } | sha256sum | cut -d ' ' -f1
)
applied="$target $dependency_id"
restart_stamp="$git_dir/klonkt-last-restart"
dependency_stamp="$D/node_modules/.klonkt-dependencies"

# Streng: alles moet in DEZE map staan. De tijdelijke map ligt binnen de
# checkout, en een gewone require zoekt omhoog; dan vindt hij de oude, werkende
# installatie en keurt hij een kapotte nieuwe goed. Zo ging het op 9 december
# 2026: npm ci gaf exit 0 en liet better-sqlite3 als lege map achter. Bij
# dezelfde better-sqlite3-versie klopte ook de versievergelijking.
check_deps() {
  as_app bash -c 'cd "$1" && exec node -e "$2"' -- "$1" '
    const fs = require("fs"), path = require("path");
    const root = fs.realpathSync(process.cwd());
    const nm = path.join(root, "node_modules");
    const pkg = JSON.parse(fs.readFileSync(path.join(root, "package.json"), "utf8"));
    const missing = Object.keys(pkg.dependencies || {})
      .filter((name) => !fs.existsSync(path.join(nm, name, "package.json")));
    if (missing.length) throw new Error("missing from " + nm + ": " + missing.join(", "));
    const lock = JSON.parse(fs.readFileSync(path.join(root, "package-lock.json"), "utf8"));
    const expected = lock.packages["node_modules/better-sqlite3"].version;
    const where = require.resolve("better-sqlite3");
    if (!where.startsWith(nm + path.sep)) throw new Error("better-sqlite3 resolved outside " + nm + ": " + where);
    const actual = JSON.parse(fs.readFileSync(path.join(nm, "better-sqlite3", "package.json"), "utf8")).version;
    if (actual !== expected) throw new Error("better-sqlite3: expected " + expected + ", installed " + actual);
    const db = new (require(where))(":memory:");
    db.prepare("SELECT 1").get();
    db.close();
  '
}

stage=
cleanup() {
  [ -n "$stage" ] || return 0
  # Laat een eventuele reservekopie staan als de installatiemap niet hersteld kan worden.
  if { [ -e "$stage/previous" ] || [ -L "$stage/previous" ]; } &&
     [ ! -e "$D/node_modules" ] && [ ! -L "$D/node_modules" ]; then
    as_app mv -T -- "$stage/previous" "$D/node_modules" || return 1
  fi
  as_app rm -rf -- "$stage"
}
trap cleanup EXIT

if [ "$(as_app cat "$dependency_stamp" 2>/dev/null || true)" != "$dependency_id" ] ||
   ! check_deps "$D" >/dev/null 2>&1; then
  echo "Installing Klonkt dependencies before switching versions..."
  stage=$(as_app mktemp -d "$D/.klonkt-deps.XXXXXX")
  git_app archive "$target" | as_app tar -x -C "$stage"
  if ! as_app env HOME="$CODE_HOME" npm --prefix "$stage" ci --omit=dev || ! check_deps "$stage"; then
    echo "Dependency installation failed. Retry klonkt-update after fixing the error above." >&2
    exit 1
  fi
  printf '%s\n' "$dependency_id" | as_app tee "$stage/node_modules/.klonkt-dependencies" >/dev/null
fi

if [ "$previous" = "$target" ] && [ -z "$stage" ] &&
   [ "$(as_app cat "$restart_stamp" 2>/dev/null || true)" = "$applied" ]; then
  echo "Klonkt is already up to date ($target)."
  exit 0
fi

services=()
for d in "$DATA_ROOT"/*/; do
  [ -f "$d/.env" ] || continue
  services+=("klonkt@$(basename "$d")")
done
if [ "${#services[@]}" = 0 ]; then services=(klonkt); fi

if [ "$previous" != "$target" ]; then
  git_app checkout -qf -B "$BRANCH" "$target"
fi
if [ -n "$stage" ]; then
  if [ -e "$D/node_modules" ] || [ -L "$D/node_modules" ]; then
    if ! as_app mv -T -- "$D/node_modules" "$stage/previous"; then
      git_app checkout -qf -B "$BRANCH" "$previous"
      exit 1
    fi
  fi
  if ! as_app mv -T -- "$stage/node_modules" "$D/node_modules"; then
    if [ -e "$stage/previous" ] || [ -L "$stage/previous" ]; then
      if ! as_app mv -T -- "$stage/previous" "$D/node_modules"; then
        echo "Could not restore the previous dependencies from $stage/previous." >&2
        trap - EXIT
      fi
    fi
    git_app checkout -qf -B "$BRANCH" "$previous"
    exit 1
  fi
fi

# Print ook bij een mislukte restart hoe je met passende dependencies teruggaat.
if [ "$previous" != "$target" ]; then
  printf '\nPrevious version: %s\nTo go back:\n' "$previous"
  printf '  runuser -u %q -- git -C %q checkout -qf -B %q %q\n' "$CODE_USER" "$D" "$BRANCH" "$previous"
  printf '  runuser -u %q -- env HOME=%q npm --prefix %q ci --omit=dev\n' "$CODE_USER" "$CODE_HOME" "$D"
  printf '  systemctl restart'; printf ' %q' "${services[@]}"; printf '\n\n'
fi
as_app rm -f -- "$restart_stamp"
systemctl restart "${services[@]}"
printf '%s\n' "$applied" | as_app tee "$restart_stamp" >/dev/null
echo "Klonkt updated ($target) and restarted ${#services[@]} service(s)."
EOF
}

if [ "${1:-}" = --print ]; then
  write_updater
  exit
fi
[ "$(id -u)" = 0 ] || { echo "run this as root (sudo)." >&2; exit 1; }
[ -e "$KLONKT_DIR/.git" ] || { echo "no git checkout at $KLONKT_DIR" >&2; exit 1; }

tmp=$(mktemp /usr/local/bin/.klonkt-update.XXXXXX)
trap 'rm -f -- "$tmp"' EXIT
write_updater > "$tmp"
bash -n "$tmp"
chmod 0755 "$tmp"
mv -f -- "$tmp" /usr/local/bin/klonkt-update
echo "klonkt-update rewritten: ${REMOTE}/${BRANCH} as ${CODE_USER}, code ${KLONKT_DIR}, instances under ${DATA_ROOT}"

# On a split install the old single unit must not be startable at all.
# `disable` is not enough (restart starts a disabled unit anyway) and `mask`
# refuses while the real file sits in /etc/systemd/system, the highest-priority
# directory. Moving the file aside is what actually works: systemd stops
# knowing the unit, so any restart fails loudly instead of quietly starting a
# second process that writes an empty database into the checkout.
SPLIT=0
for d in "${DATA_ROOT}"/*/; do [ -f "$d/.env" ] && SPLIT=1 && break; done
if [ "$SPLIT" = 1 ] && [ -f /etc/systemd/system/klonkt.service ]; then
  systemctl stop klonkt.service 2>/dev/null || true
  systemctl disable klonkt.service 2>/dev/null || true
  RETIRED="/etc/systemd/system/klonkt.service.retired-$(date +%Y%m%d%H%M%S)"
  if mv /etc/systemd/system/klonkt.service "$RETIRED"; then
    systemctl daemon-reload
    echo "retired klonkt.service → $RETIRED (move it back + daemon-reload to roll back)"
  else
    echo "WARNING: could not move /etc/systemd/system/klonkt.service aside."
    echo "         Until you do, any 'systemctl restart klonkt' starts a second"
    echo "         process that writes an empty database into ${KLONKT_DIR}."
  fi
fi

# A leftover storage/ in the checkout means something ran without the instance
# config. Report it; never delete it unattended — only its owner can tell
# whether it holds anything.
if [ "$SPLIT" = 1 ] && [ -e "${KLONKT_DIR}/storage" ]; then
  echo
  echo "WARNING: ${KLONKT_DIR}/storage exists while instance data lives in ${DATA_ROOT}."
  echo "         Something ran without the instance .env and wrote here. Check with:"
  echo "             sqlite3 ${KLONKT_DIR}/storage/database.sqlite 'select count(*) from posts;'"
  echo "         If it is empty, it is a stray from a resurrected klonkt.service and"
  echo "         can be removed. If it is NOT empty, do not delete it: ask first."
fi
