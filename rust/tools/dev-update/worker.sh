#!/usr/bin/env bash
# Uitsluitend dev.klonkt.com. De draaiende release en zijn database blijven
# intact totdat de nieuwe release gebouwd en geïsoleerd uitgetest is.
set -euo pipefail
umask 077
tools=$(cd -- "$(dirname -- "$0")" && pwd)
export KLONKT_DEV_UPDATE_DIR="$HOME/.local/state/klonkt/dev-update"
mkdir -p -m 700 "$KLONKT_DEV_UPDATE_DIR"
exec 8>"$KLONKT_DEV_UPDATE_DIR/update.lock"
flock --nonblock 8 || { echo 'Dev-update draait al'; exit 0; }
progress() { python3 "$tools/progress.py" "$@"; }
export -f progress
export tools
progress start
heartbeat_pid=
finish() {
    rc=$?
    trap - EXIT
    if test -n "${heartbeat_pid:-}"; then
        kill "$heartbeat_pid" 2>/dev/null || true
        wait "$heartbeat_pid" 2>/dev/null || true
    fi
    if test "$rc" -ne 0; then progress phase failed || true; fi
    exit "$rc"
}
trap finish EXIT
trap 'exit 143' TERM
trap 'exit 130' INT
parent=$$
(
    while kill -0 "$parent" 2>/dev/null; do
        sleep 4
        kill -0 "$parent" 2>/dev/null || break
        progress heartbeat || true
    done
) 8>&- &
heartbeat_pid=$!

old_pid=$(systemctl show klonkt-dev-rust.service -p MainPID --value)
test "$old_pid" -gt 0
old=$(dirname -- "$(readlink "/proc/$old_pid/exe")")
case "$old" in "$HOME"/apps/klonkt-dev-rust-*) ;; *) echo 'Onverwachte dev-release' >&2; exit 1 ;; esac
test "$(readlink "/proc/$old_pid/exe")" = "$old/klonkt"
test "$(readlink "/proc/$old_pid/cwd")" = "$old/src"
progress seed "$old/build.log"

export GIT_TERMINAL_PROMPT=0
url=https://github.com/roboburr/klonkt.git
branch=wip/rust-rewrite
revision=$(timeout 60s git ls-remote --exit-code "$url" "refs/heads/$branch" | cut -f1)
[[ "$revision" =~ ^[0-9a-f]{40,64}$ ]]
current=$(git -C "$old/src" rev-parse HEAD)
progress target "$revision"
if test "$revision" = "$current"; then
    progress phase up_to_date
    exit 0
fi

# Elke poging krijgt een eigen releasemap. Nooit een oude release overschrijven,
# ook niet na een afgebroken update of wanneer de branch eerder terugging.
progress phase staging
stage=$(mktemp -d "$HOME/apps/klonkt-dev-rust-${revision:0:12}.XXXXXXXX")
bash "$tools/stage.sh" "$stage" "$revision" "$old"
# Laat een nieuwere source-release ook de updater zelf kunnen bijwerken.
# De geïnstalleerde launcher blijft de fallback voor oudere revisies.
next_tools="$stage/src/rust/tools/dev-update"
if test -x "$next_tools/launch.sh" && test -f "$next_tools/worker.sh"; then
    ln -s "$next_tools/launch.sh" "$stage/klonkt-rust-update.sh"
else
    ln -s "$tools/launch.sh" "$stage/klonkt-rust-update.sh"
fi
progress phase trial
sudo -n unshare -n bash -c 'ip link set lo up; exec runuser -u "$1" -- bash "$2" "$3"' -- "$(id -un)" "$tools/trial.sh" "$stage"
bash "$tools/cutover.sh" "$stage" "$old"
progress phase ready
