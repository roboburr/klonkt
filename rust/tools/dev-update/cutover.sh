#!/usr/bin/env bash
set -euo pipefail
umask 077
stage=$1
old=$2
live=/srv/klonkt-dev
unit=klonkt-dev-rust.service
unit_path=/etc/systemd/system/$unit
socket=klonkt-dev-rust.socket
socket_path=/etc/systemd/system/$socket
revision=$(git -C "$stage/src" rev-parse HEAD)
short=${revision:0:12}
test -f "$stage/isolated-trial-passed"
test -x "$stage/klonkt"
test -z "$(git -C "$stage/src" status --porcelain --untracked-files=no)"
test "$(cat "$stage/src/.klonkt-version")" = "$revision"
test -f "$stage/src/rust/data/platforms.json"
test -f "$stage/src/rust/locales/i18n.json"
test -f "$stage/src/rust/src/routes/sw.js"

exec 9>/tmp/klonkt-autofollow.lock
flock -w 15 9
old_pid=$(systemctl show "$unit" -p MainPID --value)
test "$old_pid" -gt 0
test "$(readlink "/proc/$old_pid/exe")" = "$old/klonkt"
grep -Fxq "ExecStart=$old/klonkt" "$unit_path"
grep -Fxq "WorkingDirectory=$old/src" "$unit_path"
grep -q 'reverse_proxy localhost:3050' /etc/caddy/sites.d/dev-klonkt.caddy

bootstrap=false
socket_active=false
if systemctl is-active --quiet "$socket"; then
    socket_active=true
elif [[ "${KLONKT_DEV_SOCKET_ACTIVATION:-0}" == 1 ]]; then
    # Een bestaande socketconfiguratie kan door de hostbeheerder zijn ingesteld.
    # Alleen een nog niet bestaande socket aanmaken en bij rollback verwijderen.
    test ! -e "$socket_path"
    test ! -L "$socket_path"
    test "$(systemctl show "$socket" -p LoadState --value 2>/dev/null || true)" = not-found
    bootstrap=true
fi

progress phase backup
backup=$(mktemp -d "$stage/backup.XXXXXXXX")
install -m 600 "$unit_path" "$backup/$unit"
python3 "$stage/db.py" "$live/storage/database.sqlite" "$backup/database.sqlite" > "$backup/database-stats.json"
echo "Backup ready: $backup"

# Verbind pas na de geïsoleerde proef de nieuwe broncodemap met live-opslag.
test "$(readlink "$stage/src/storage")" = "$stage/trial/storage"
ln -sfnT "$live/storage" "$stage/src/storage"
test -f "$stage/src/.env" && test ! -L "$stage/src/.env"
mv "$stage/src/.env" "$stage/trial/dotenv"
ln -s "$live/.env" "$stage/src/.env"

python3 - "$backup/$unit" "$stage/$unit" "$stage" "$old" "$live" "$bootstrap" "$socket" <<'PY'
import sys
from pathlib import Path
prior, dest, stage, old, live, bootstrap, socket=sys.argv[1:]
s=Path(prior).read_text()
s=s.replace(old, stage).replace(f'WorkingDirectory={live}',f'WorkingDirectory={stage}/src')
# De vorige Rust-unit bevat al de juiste updatebranch en een Rust-specifiek
# pad voor de updater. Alle paden naar de vorige release zijn hierboven
# vervangen.
assert s.count(f'ExecStart={stage}/klonkt') == 1
assert s.count(f'WorkingDirectory={stage}/src') == 1
# De status blijft tijdens én na herstart op dezelfde private instancemap.
import os
status = 'Environment=KLONKT_UPDATE_STATUS=' + os.environ['KLONKT_DEV_UPDATE_DIR'] + '/status.json'
lines = [line for line in s.splitlines() if not line.startswith('Environment=KLONKT_UPDATE_STATUS=')]
k = lines.index('[Service]') + 1
lines.insert(k, status)
if bootstrap == 'true':
    k = lines.index('[Unit]') + 1
    lines[k:k] = [f'Requires={socket}', f'After={socket}']
    k = lines.index('[Service]') + 1
    lines.insert(k, f'Sockets={socket}')
Path(dest).write_text('\n'.join(lines) + '\n')
PY
if "$bootstrap"; then
    cat > "$stage/$socket" <<'SOCKET'
[Unit]
Description=Klonkt dev listening socket

[Socket]
ListenStream=127.0.0.1:3050
Accept=no
Service=klonkt-dev-rust.service
Backlog=256

[Install]
WantedBy=sockets.target
SOCKET
    sudo -n systemd-analyze verify "$stage/$unit" "$stage/$socket"
else
    sudo -n systemd-analyze verify "$stage/$unit"
fi

atomic_unit() {
    local src=$1 dest=$2
    sudo -n install -m 644 "$src" "$dest.klonkt-update-new" &&
        sudo -n mv -fT "$dest.klonkt-update-new" "$dest"
}
changed=false
socket_created=false
migration_started=false
recover() {
    rc=$?
    trap - EXIT
    if "$changed" && test "$rc" -ne 0; then
        echo "Cutover failed. Restoring previous Rust service from $backup" >&2
        progress phase rollback || true
        if "$socket_created"; then
            # Alleen de zojuist aangemaakte socket terugdraaien. Een bestaande
            # luistersocket houdt ook tijdens een rollback nieuwe connecties vast.
            if "$migration_started"; then sudo -n systemctl stop "$unit" || true; fi
            sudo -n systemctl disable --now "$socket" || true
            sudo -n unlink "$socket_path" || true
        fi
        if atomic_unit "$backup/$unit" "$unit_path" && sudo -n systemctl daemon-reload; then
            sudo -n systemctl restart "$unit" || echo 'Automatic service recovery failed' >&2
        else
            echo 'Automatic unit recovery failed' >&2
        fi
    fi
    exit "$rc"
}
trap recover EXIT
trap 'exit 143' TERM
trap 'exit 130' INT
progress phase switching
changed=true
atomic_unit "$stage/$unit" "$unit_path"
if "$bootstrap"; then
    atomic_unit "$stage/$socket" "$socket_path"
    socket_created=true
fi
sudo -n systemctl daemon-reload
if "$bootstrap"; then
    migration_started=true
    sudo -n systemctl stop "$unit"
    sudo -n systemctl enable --now "$socket"
    sudo -n systemctl start "$unit"
else
    # Bij volgende updates blijft de reeds actieve socket live en kan
    # systemd tijdens de korte servicestart inkomende connecties bewaren.
    sudo -n systemctl restart "$unit"
fi
progress phase verifying
healthy=false
for _ in {1..30}; do
    if curl -fsS --max-time 3 -o "$backup/rust-home.html" https://dev.klonkt.com/ &&
       grep -Fq "live-views.js?v=$short" "$backup/rust-home.html"; then
        healthy=true
        break
    fi
    sleep 1
done
"$healthy"
for path in /feed.xml /auth/admin /assets/js/htmx.min.js /assets/css/style.css /changelog /nodeinfo/2.1 /manifest.webmanifest /sw.js; do
    curl -fsS --max-time 8 -o /dev/null -w "%{http_code} $path\n" "https://dev.klonkt.com$path"
done
curl -fsS --max-time 8 https://dev.klonkt.com/sw.js -o "$backup/live-sw.js"
cmp "$stage/src/rust/src/routes/sw.js" "$backup/live-sw.js"
python3 "$stage/db.py" "$live/storage/database.sqlite" > "$backup/database-after.json"
pid=$(systemctl show "$unit" -p MainPID --value)
test "$pid" -gt 0
systemctl is-active --quiet "$unit"
if "$bootstrap" || "$socket_active"; then systemctl is-active --quiet "$socket"; fi
test "$(readlink "/proc/$pid/exe")" = "$stage/klonkt"
test "$(readlink "/proc/$pid/cwd")" = "$stage/src"
pm2_pid=$(pm2 pid klonkt-dev)
test -z "$pm2_pid" || test "$pm2_pid" = 0
changed=false
trap - EXIT
systemctl show "$unit" -p MainPID -p ActiveState -p UnitFileState -p WorkingDirectory
if "$bootstrap"; then
    printf 'Rollback de socketmigratie eerst: sudo systemctl stop %q && sudo systemctl disable --now %q && sudo unlink %q\n' "$unit" "$socket" "$socket_path"
fi
printf 'Live revision: %s\nRollback: sudo install -m 644 %q %q && sudo systemctl daemon-reload && sudo systemctl restart %q\n' "$revision" "$backup/$unit" "$unit_path" "$unit"
