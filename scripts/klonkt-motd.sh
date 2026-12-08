#!/usr/bin/env bash
#
# Klonkt — a status block for the login message (MOTD) of a Klonkt server:
# which code runs and whether a pull or restart is pending, what each site
# uses in memory and disk, other containers and their versions, waiting
# upgrades, and how much Docker could give back.
#
# install.sh puts a root-owned COPY in /etc/update-motd.d/60-klonkt, not a
# link: pam_motd runs it as root at every SSH login, and the checkout is
# writable by the service user. After this file changes, refresh the copy:
#
#     sudo bash /opt/klonkt/scripts/klonkt-motd.sh --install
#
# See the block without logging in:  sudo /etc/update-motd.d/60-klonkt
#
# Read-only apart from its cache: it never fetches, pulls or prunes.
#
set -u

if [ "${1:-}" = --install ]; then
  [ "$(id -u)" = 0 ] || { echo "Run as root." >&2; exit 1; }
  src="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/$(basename "${BASH_SOURCE[0]}")"
  dir="${KLONKT_DIR:-$(cd "$(dirname "$src")/.." && pwd)}"
  data="${KLONKT_DATA_ROOT:-/var/lib/klonkt}"
  dest=/etc/update-motd.d/60-klonkt
  mkdir -p /etc/update-motd.d
  tmp=$(mktemp)
  sed -e "s|^KLONKT_DIR=.*|KLONKT_DIR=\"$dir\"|" -e "s|^DATA_ROOT=.*|DATA_ROOT=\"$data\"|" "$src" > "$tmp"
  install -o root -g root -m 755 "$tmp" "$dest"
  rm -f "$tmp"
  echo "Installed $dest (code: $dir, data: $data)"
  exit 0
fi

KLONKT_DIR="/opt/klonkt"          # --install writes this server's paths here
DATA_ROOT="/var/lib/klonkt"
DOCKER_WARN_BYTES=$((1024 ** 3))  # warn when Docker can give back this much
CACHE="${KLONKT_MOTD_CACHE:-/var/cache/klonkt-motd}"
SIZE_TTL=900                      # disk sizes: recount after 15 minutes

B=$'\e[1m'; Y=$'\e[33m'; D=$'\e[2m'; R=$'\e[0m'
now=$(date +%s)
mkdir -p "$CACHE" 2>/dev/null

have() { command -v "$1" >/dev/null 2>&1; }
human() { # bytes → 1.5G
  case "${1:-}" in ''|*[!0-9]*) printf '–'; return;; esac
  numfmt --to=iec --format='%.1f' "$1" 2>/dev/null | sed 's/\.0\([A-Z]\)/\1/;s/\.0$//' || printf '%sB' "$1"
}
ago() { # seconds → 5m / 3h / 2d
  local s=$1
  if [ "$s" -lt 3600 ]; then printf '%dm' $((s / 60))
  elif [ "$s" -lt 172800 ]; then printf '%dh' $((s / 3600))
  else printf '%dd' $((s / 86400)); fi
}
when() { date -d "@$1" '+%-d %b %H:%M' 2>/dev/null; }
warn() { printf '  %s!%s %s\n' "$Y" "$R" "$*"; }
row()  { printf '  %-11s %s\n' "$1" "$2"; }

# A cached answer stays good for TTL seconds, and only while it is newer than
# every file named after `--`. Prints the answer; recomputes when stale.
cached() { # key ttl cmd... [-- dep...]
  local key=$1 ttl=$2; shift 2
  local cmd=() deps=() f="$CACHE/$key"
  while [ $# -gt 0 ] && [ "$1" != -- ]; do cmd+=("$1"); shift; done
  [ "${1:-}" = -- ] && { shift; deps=("$@"); }
  if [ -f "$f" ] && [ $((now - $(stat -c %Y "$f"))) -lt "$ttl" ]; then
    local fresh=1 d
    for d in "${deps[@]+"${deps[@]}"}"; do [ "$d" -nt "$f" ] && fresh=0; done
    [ "$fresh" = 1 ] && { cat "$f"; return; }
  fi
  "${cmd[@]}" > "$f.tmp" 2>/dev/null && mv -f "$f.tmp" "$f"
  cat "$f" 2>/dev/null
}
dir_bytes() { [ -e "$1" ] && cached "du$(printf '%s' "$1" | tr / _)" "$SIZE_TTL" du -sb "$1" | cut -f1; }

printf '\n%sKlonkt%s\n' "$B" "$R"

# ── The code ───────────────────────────────────────────────────────────────
G=(git -c safe.directory="$KLONKT_DIR" -C "$KLONKT_DIR")
# Does a unit started at $1 run older code than the checkout? Find what HEAD
# was then (the reflog), and only count files the server runs: a pull that
# only touched scripts or docs needs no restart.
runs_old_code() {
  local at=$1 hash ts was=""
  while read -r hash ts; do
    ts=$(printf '%s' "$ts" | tr -dc 0-9)
    [ -n "$ts" ] && [ "$ts" -le "$at" ] && { was=$hash; break; }
  done < <("${G[@]}" log -g --format='%H %gd' --date=unix HEAD 2>/dev/null)
  [ -n "$was" ] || return 1
  ! "${G[@]}" diff --quiet "$was" HEAD -- . ':(exclude)scripts' ':(exclude)deploy' \
      ':(exclude)test' ':(exclude)*.md' ':(exclude).beads' 2>/dev/null
}
if [ -d "$KLONKT_DIR/.git" ] && have git; then
  branch=$("${G[@]}" symbolic-ref -q --short HEAD 2>/dev/null || echo detached)
  head=$("${G[@]}" log -1 --format='%h %ct' 2>/dev/null)
  version=$(sed -n 's/^ *"version": *"\([^"]*\)".*/\1/p' "$KLONKT_DIR/package.json" 2>/dev/null | head -1)
  node=$(have node && node -v 2>/dev/null)
  row code "$branch @ ${head%% *} · ${version:-?} · $(when "${head##* }")${node:+ · Node $node}"
  # Behind, as of the last fetch: this never fetches itself.
  if [ "$branch" != detached ]; then
    fetched=$(stat -c %Y "$KLONKT_DIR/.git/FETCH_HEAD" 2>/dev/null || echo 0)
    for ref in $("${G[@]}" for-each-ref --format='%(refname:short)' "refs/remotes/*/$branch" 2>/dev/null); do
      n=$("${G[@]}" rev-list --count "HEAD..$ref" 2>/dev/null || echo 0)
      [ "$n" -gt 0 ] && warn "$n commit(s) behind $ref (as of the fetch $(ago $((now - fetched))) ago): git pull ${ref%%/*} $branch"
    done
  fi
fi

# ── Sites: memory and disk ─────────────────────────────────────────────────
mem_total=0; disk_total=0; stale=()
units=$(systemctl list-units --all --plain --no-legend 'klonkt@*.service' 'klonkt.service' 2>/dev/null | awk '{print $1}')
kc=""   # Klonkt in Docker (Klonkt-PAP and the like): id name image project
# Only running ones: a stopped Klonkt container is a leftover, counted under docker below.
have docker && kc=$(docker ps --no-trunc --format '{{.ID}} {{.Names}} {{.Image}} {{.Label "com.docker.compose.project"}}' 2>/dev/null \
  | awk '{ for (i = 2; i <= NF; i++) if ($i ~ /klonkt/) { print; next } }')
[ -n "$units$kc" ] && printf '  %s%-11s %-9s %7s %7s%s\n' "$D" site state memory data "$R"

# Id|ActiveState|MemoryCurrent|ActiveEnterTimestamp per unit, in one call.
[ -n "$units" ] && systemctl show -p Id -p ActiveState -p MemoryCurrent -p ActiveEnterTimestamp $units 2>/dev/null \
  | awk -v RS= -F'\n' '{ delete v; for (i = 1; i <= NF; i++) { k = $i; sub(/=.*/, "", k); x = $i; sub(/^[^=]*=/, "", x); v[k] = x }
                        print v["Id"] "|" v["ActiveState"] "|" v["MemoryCurrent"] "|" v["ActiveEnterTimestamp"] }' > "$CACHE/units.now"
while IFS='|' read -r u state mem since; do
  [ -n "$u" ] || continue
  slug=${u#klonkt@}; slug=${slug%.service}
  case "$mem" in ''|*[!0-9]*) mem=;; *) mem_total=$((mem_total + mem));; esac
  if [ "$u" = klonkt.service ]; then data_dir="$KLONKT_DIR/storage"; else data_dir="$DATA_ROOT/$slug"; fi
  bytes=$(dir_bytes "$data_dir"); disk_total=$((disk_total + ${bytes:-0}))
  printf '  %-11s %-9s %7s %7s\n' "$slug" "$state" "$(human "$mem")" "$(human "$bytes")"
  started=$(date -d "$since" +%s 2>/dev/null || echo 0)
  [ "$state" = active ] && [ -d "$KLONKT_DIR/.git" ] && runs_old_code "$started" && stale+=("$slug")
done < <([ -n "$units" ] && cat "$CACHE/units.now")

# Memory from the container's cgroup, disk from its mounts, version from the
# checkout it was built from.
while read -r id name image proj; do
  [ -n "$id" ] || continue
  info=$(docker inspect --format '{{if .State.Health}}{{.State.Health.Status}}{{else}}{{.State.Status}}{{end}}|{{.Image}}|{{index .Config.Labels "com.docker.compose.project.working_dir"}}|{{range .Mounts}}{{.Source}} {{end}}' "$id" 2>/dev/null) || continue
  IFS='|' read -r health imgid wd mounts <<< "$info"
  mem=$(cat "/sys/fs/cgroup/system.slice/docker-$id.scope/memory.current" 2>/dev/null)
  case "$mem" in ''|*[!0-9]*) mem=;; *) mem_total=$((mem_total + mem));; esac
  bytes=0; for m in $mounts; do b=$(dir_bytes "$m"); bytes=$((bytes + ${b:-0})); done
  disk_total=$((disk_total + bytes))
  built=$(date -d "$(docker image inspect --format '{{.Created}}' "$imgid" 2>/dev/null)" +%s 2>/dev/null || echo "$now")
  rev=""; [ -n "$wd" ] && rev=$(git -c safe.directory="$wd" -C "$wd" log -1 --format=%h 2>/dev/null)
  label=${proj:-$name}
  printf '  %-11s %-9s %7s %7s  %sdocker%s, built %s ago%s\n' "${label:0:11}" "$health" "$(human "$mem")" "$(human "$bytes")" \
    "$D" "${rev:+ $rev}" "$(ago $((now - built)))" "$R"
done <<< "$kc"
[ -n "$units$kc" ] && printf '  %-11s %-9s %7s %7s\n' total '' "$(human "$mem_total")" "$(human "$disk_total")"
[ ${#stale[@]} -gt 0 ] && warn "${stale[*]} still run(s) older code: systemctl restart 'klonkt@*'"

# ── Other containers and their versions ────────────────────────────────────
if have docker; then
  others=$(docker ps -q 2>/dev/null | xargs -r docker inspect --format '{{.Name}} {{index .Config.Labels "org.opencontainers.image.version"}} {{if .State.Health}}{{.State.Health.Status}}{{end}}' 2>/dev/null \
    | sed 's|^/||' | grep -v klonkt | awk '{ s = $1; if ($2 != "") s = s " " $2; if ($3 != "" && $3 != "healthy") s = s " (" $3 ")"; printf "%s%s", sep, s; sep = ", " }')
  [ -n "$others" ] && row containers "$others"
fi

# ── The server ─────────────────────────────────────────────────────────────
read -r _ mt mu _ < <(free -b | awk '/^Mem:/ {print $1, $2, $3, $7}')
read -r ds dused dp < <(df -B1 --output=size,used,pcent / | tail -1)
row server "RAM $(human "$mu") of $(human "$mt") used · disk $(human "$dused") of $(human "$ds") ($dp)"
case "${dp%\%}" in [0-9]*) [ "${dp%\%}" -ge 90 ] && warn "the disk is ${dp} full";; esac

# ── Upgrades ───────────────────────────────────────────────────────────────
if have apt; then
  # apt is slow (~0.7 s); its answer only changes with the package lists or dpkg.
  up=$(cached apt-upgradable 86400 apt list --upgradable -- /var/lib/dpkg/status /var/lib/apt/lists \
       | awk -F'[ /]' '/upgradable from/ { from = $NF; sub(/]$/, "", from); printf "%s %s → %s\n", $1, from, $3 }')
  n=$(printf '%s' "$up" | grep -c .)
  uu=""; eval "$(apt-config shell uu APT::Periodic::Unattended-Upgrade 2>/dev/null)"
  auto=$([ -n "$uu" ] && [ "$uu" != 0 ] && echo "unattended-upgrades on" || echo "unattended-upgrades OFF")
  if [ "$n" -eq 0 ]; then row upgrades "none waiting ($auto)"
  elif [ "$n" -le 3 ]; then row upgrades "$(printf '%s' "$up" | paste -sd, - | sed 's/,/, /g') ($auto)"
  else row upgrades "$n packages waiting ($auto)"; fi
fi
[ -f /var/run/reboot-required ] && warn "reboot required$( [ -f /var/run/reboot-required.pkgs ] && printf ' for %s' "$(paste -sd' ' /var/run/reboot-required.pkgs)")"

# ── Docker leftovers ───────────────────────────────────────────────────────
# `docker system df` can take a second or more; its answer is kept 10 minutes.
docker_leftovers() {
  local img=0 ctr=0 bld=0 type rec v
  si() { sed 's/kB$/K/;s/B$//' | numfmt --from=si 2>/dev/null || echo 0; }
  while IFS='|' read -r type rec; do
    v=$(printf '%s' "${rec%% *}" | si)
    case "$type" in Images) img=$v;; Containers) ctr=$v;; "Build Cache") bld=$v;; esac
  done < <(timeout 5 docker system df --format '{{.Type}}|{{.Reclaimable}}')
  echo "$((img + ctr + bld)) $bld $(docker ps -aq --filter status=exited --filter status=created | grep -c .) $(docker images -qf dangling=true | grep -c .)"
}
if have docker; then
  read -r total bld stopped dangling < <(cached docker-leftovers 600 docker_leftovers)
  if [ "${total:-0}" -gt 0 ] || [ "${stopped:-0}" -gt 0 ]; then
    what="$stopped stopped container(s), $dangling untagged image(s), $(human "$bld") build cache"
    if [ "$total" -ge "$DOCKER_WARN_BYTES" ]; then
      warn "Docker can give back $(human "$total"): $what"
      printf '    %sdocker system prune   (and the build cache: docker builder prune -a)%s\n' "$D" "$R"
    else
      row docker "$(human "$total") to reclaim: $what"
    fi
  fi
fi
echo
