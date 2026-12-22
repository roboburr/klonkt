#!/usr/bin/env bash
# Start de dev-update buiten de cgroup van de draaiende Klonkt-service.
set -euo pipefail
umask 077
tools=$(cd -- "$(dirname -- "$(readlink -f -- "$0")")" && pwd)
# De system-service van Klonkt erft niet altijd de omgeving van de user-manager.
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
export DBUS_SESSION_BUS_ADDRESS="${DBUS_SESSION_BUS_ADDRESS:-unix:path=$XDG_RUNTIME_DIR/bus}"
test -S "$XDG_RUNTIME_DIR/bus"
environment=()
if [[ -n "${KLONKT_BUILD_LOCK:-}" ]]; then environment+=("--setenv=KLONKT_BUILD_LOCK=$KLONKT_BUILD_LOCK"); fi
if [[ -n "${KLONKT_DEV_SOCKET_ACTIVATION:-}" ]]; then environment+=("--setenv=KLONKT_DEV_SOCKET_ACTIVATION=$KLONKT_DEV_SOCKET_ACTIVATION"); fi
exec systemd-run --user --quiet --collect --unit=klonkt-dev-self-update "${environment[@]}" \
    --property=MemoryMax=1400M --property=MemorySwapMax=0 --property=CPUQuota=100% \
    /usr/bin/nice -n 10 /bin/bash "$tools/worker.sh"
