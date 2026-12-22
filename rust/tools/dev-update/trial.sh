#!/usr/bin/env bash
set -euo pipefail
umask 077
stage=$1
trial="$stage/trial"
cd "$stage/src"
test -x "$stage/klonkt"
test "$(ip -o link show | cut -d: -f2 | xargs)" = lo
test "$(readlink storage)" = "$trial/storage"
set -a
source "$trial/runtime.env"
set +a
export HOST=127.0.0.1 PORT=13050 KLONKT_NO_BG=1
export DATABASE_PATH="$trial/storage/database.sqlite"
export MEDIA_PATH="$trial/storage/media" AUDIO_PATH="$trial/storage/audio"
export KLONKT_TEMPLATES="$stage/src/rust/templates"
export ASSETS_DIR="$stage/src/src/assets" THEMES_DIR="$stage/src/src/themes"
export KLONKT_UPDATE_SCRIPT="$stage/klonkt-rust-update.sh"
export TZ=UTC
python3 "$stage/db.py" "$DATABASE_PATH" > "$trial/before.json"
child=
stop_server() {
    if test -n "${child:-}"; then
        kill -TERM "$child" 2>/dev/null || true
        wait "$child" 2>/dev/null || true
        child=
    fi
}
trap stop_server EXIT
"$stage/klonkt" > "$trial/rust.log" 2>&1 &
child=$!
healthy=false
for _ in {1..40}; do
    if curl -fsS --connect-timeout 1 --max-time 2 -o "$trial/home.html" \
        -H 'Host: dev.klonkt.com' -H 'X-Forwarded-Proto: https' "http://127.0.0.1:$PORT/"; then
        healthy=true
        break
    fi
    kill -0 "$child" || break
    sleep .25
done
"$healthy"
revision=$(cut -c1-12 "$stage/src/.klonkt-version")
grep -Fq "live-views.js?v=$revision" "$trial/home.html"
media=$(python3 - "$MEDIA_PATH" <<'PY'
from pathlib import Path
from sys import argv
from urllib.parse import quote
root = Path(argv[1]); sample = next((p for p in root.rglob('*') if p.is_file()), None)
if sample: print('/media/' + quote(sample.relative_to(root).as_posix()))
PY
)
if test -n "$media"; then
    python3 "$stage/smoke.py" probe "$trial" dev.klonkt.com "$PORT" --media "$media"
else
    python3 "$stage/smoke.py" probe "$trial" dev.klonkt.com "$PORT"
fi
for path in /assets/js/htmx.min.js /manifest.webmanifest /nodeinfo/2.1 /changelog; do
    curl -fsS --connect-timeout 2 --max-time 5 -o /dev/null -H 'Host: dev.klonkt.com' -H 'X-Forwarded-Proto: https' -w "%{http_code} $path\n" "http://127.0.0.1:$PORT$path"
done
curl -fsS --connect-timeout 2 --max-time 5 -H 'Host: dev.klonkt.com' -H 'X-Forwarded-Proto: https' "http://127.0.0.1:$PORT/.well-known/oauth-authorization-server" |
    python3 -c 'import json,sys; assert json.load(sys.stdin)["token_endpoint"].endswith("/oauth/token"); print("OAuth discovery valid")'
curl -fsS --connect-timeout 2 --max-time 5 -H 'Host: dev.klonkt.com' -H 'X-Forwarded-Proto: https' "http://127.0.0.1:$PORT/sw.js" -o "$trial/sw.js"
cmp "$stage/src/rust/src/routes/sw.js" "$trial/sw.js"
echo "Runtime service worker matches source"
stop_server
python3 "$stage/db.py" "$DATABASE_PATH" > "$trial/after.json"
python3 - "$trial" <<'PY'
import json,sys
from pathlib import Path
trial=Path(sys.argv[1]); before=json.loads((trial/'before.json').read_text()); after=json.loads((trial/'after.json').read_text())
for name in before.keys()-{'sessions'}:
    if before[name]!=after.get(name): raise SystemExit(f'Unexpected core row-count change in {name}')
print('SQLite integrity and core row counts verified')
PY
touch "$stage/isolated-trial-passed"
