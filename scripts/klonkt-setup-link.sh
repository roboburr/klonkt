#!/usr/bin/env bash
#
# Print the link that creates a new instance's first account. A fresh Klonkt
# asks for a setup code there, so that a stranger cannot claim the site first;
# the code is in .setup-code next to the database (src/services/SetupCode.js).
#
#     sudo bash scripts/klonkt-setup-link.sh <slug | path/to/.env>
#
# The installer and klonkt-add-instance.sh end with this. Run it yourself when
# you closed that terminal. Prints the link and nothing else.
#
# Exit status: 0 link printed, 1 no answer or no code found, 2 usage,
#              3 there already is an account, so there is nothing to set up.

set -euo pipefail

KLONKT_DIR="${KLONKT_DIR:-/opt/klonkt}"
DATA_ROOT="${KLONKT_DATA_ROOT:-/var/lib/klonkt}"
WAIT="${KLONKT_SETUP_WAIT:-30}"   # seconds; a first start creates the database

[ $# -eq 1 ] || { echo "usage: $0 <slug | path/to/.env>" >&2; exit 2; }
ENV_FILE="$1"
case "$ENV_FILE" in */*) ;; *) ENV_FILE="$DATA_ROOT/$1/.env" ;; esac
[ -r "$ENV_FILE" ] || { echo "cannot read $ENV_FILE (run this as root)" >&2; exit 1; }

# Read, never source: an .env is data.
value() {
  { grep -m1 "^$1=" "$ENV_FILE" || true; } | cut -d= -f2- | tr -d '\r' | sed -e "s/^[\"']//" -e "s/[\"']\$//"
}
PORT="$(value PORT)"; PORT="${PORT:-3000}"
BASE="$(value PUBLIC_BASE_URL)"; BASE="${BASE%/}"; BASE="${BASE:-http://localhost:${PORT}}"
DATABASE="$(value DATABASE_PATH)"; DATABASE="${DATABASE:-storage/database.sqlite}"
case "$DATABASE" in /*) ;; *) DATABASE="$KLONKT_DIR/$DATABASE" ;; esac
CODE_FILE="$(dirname "$DATABASE")/.setup-code"

STATUS=000
for _ in $(seq 1 "$WAIT"); do
  STATUS="$(curl -s -o /dev/null --max-time 5 -w '%{http_code}' "http://127.0.0.1:${PORT}/auth/register" || true)"
  [ "$STATUS" = 000 ] || break
  sleep 1
done
case "$STATUS" in
  200) ;;
  302) exit 3 ;;   # on to the login page: the first account exists
  *) echo "no answer from 127.0.0.1:${PORT} (status ${STATUS})" >&2; exit 1 ;;
esac

# Chosen by the operator: they know it, and it does not belong on a screen.
if [ "$(value KLONKT_SETUP_CODE | tr -cd '0-9A-Za-z' | wc -c)" -ge 8 ]; then
  echo "${BASE}/auth/register  (with your own KLONKT_SETUP_CODE)"
  exit 0
fi
CODE="$( { cat "$CODE_FILE" 2>/dev/null || true; } | tr -cd '0-9A-Z-')"
[ -n "$CODE" ] || { echo "no setup code in $CODE_FILE; look in the log for auth/register" >&2; exit 1; }
echo "${BASE}/auth/register?code=${CODE}"
