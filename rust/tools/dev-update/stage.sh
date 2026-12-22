#!/usr/bin/env bash
set -euo pipefail
umask 077
stage=$1
revision=$2
old=$3
live=/srv/klonkt-dev
mkdir -p -m 700 "$stage"
git init --quiet "$stage/src"
git -C "$stage/src" remote add origin https://github.com/roboburr/klonkt.git
# Bouw precies de gecontroleerde revisie, ook als de branch intussen doorloopt.
git -C "$stage/src" fetch --quiet --depth 1 origin "$revision"
git -C "$stage/src" checkout --quiet -b wip/rust-rewrite FETCH_HEAD
git -C "$stage/src" update-ref refs/remotes/origin/wip/rust-rewrite "$revision"
git -C "$stage/src" config branch.wip/rust-rewrite.remote origin
git -C "$stage/src" config branch.wip/rust-rewrite.merge refs/heads/wip/rust-rewrite
test "$(git -C "$stage/src" rev-parse HEAD)" = "$revision"
test -z "$(git -C "$stage/src" status --porcelain --untracked-files=no)"
printf '%s\n' "$revision" > "$stage/src/.klonkt-version"
install -m 600 "$old/runtime.env" "$stage/runtime.env"
install -m 600 "$old/smoke.py" "$stage/smoke.py"
install -m 600 "$old/db.py" "$stage/db.py"

# Het slot houdt ook de publicatie van de binary vast, omdat de cache
# tussen builds van verschillende revisies wordt gedeeld.
cache_parent="$HOME/.cache/klonkt"
lock_file=${KLONKT_BUILD_LOCK:-${XDG_CACHE_HOME:-$HOME/.cache}/klonkt/rust-build.lock}
mkdir -p "$cache_parent" "$(dirname "$lock_file")"
exec 9>"$lock_file"
progress phase waiting_build
flock --exclusive 9
progress phase building
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR="$cache_parent/rust-target"
if ! test -d "$CARGO_TARGET_DIR"; then
    seed=$(mktemp -d "$cache_parent/rust-target-seed.XXXXXXXX")
    if test -d "$old/src/rust/target"; then
        cp -a --reflink=auto "$old/src/rust/target/." "$seed/"
    fi
    mv -T "$seed" "$CARGO_TARGET_DIR"
fi
# Houd ook het absolute bronpad voor Cargo stabiel. Een nieuwe releasemap
# per update zou anders alle lokale crates opnieuw laten compileren. Alleen
# deze aparte bouwcheckout verandert, onder hetzelfde gedeelde slot.
build_source="$cache_parent/rust-source"
mkdir -p -m 700 "$build_source"
if ! test -d "$build_source/.git"; then git init --quiet "$build_source"; fi
test -z "$(git -C "$build_source" status --porcelain --untracked-files=no)"
git -C "$build_source" fetch --quiet --depth 1 --no-tags "$stage/src" "$revision"
git -C "$build_source" checkout --quiet --detach FETCH_HEAD
test "$(git -C "$build_source" rev-parse HEAD)" = "$revision"
test -z "$(git -C "$build_source" status --porcelain --untracked-files=no)"

printf 'Building revision %s with shared cache and build lock\n' "$revision"
cd "$build_source"
cargo +1.97.1 rustc --manifest-path rust/Cargo.toml --release --locked -j 1 \
    --bin klonkt -- -C link-arg=-fuse-ld=lld -C link-arg=-Wl,--threads=1 2>&1 | tee "$stage/build.log"
install -m 755 "$CARGO_TARGET_DIR/release/klonkt" "$stage/klonkt"
sha256sum "$stage/klonkt"
flock --unlock 9

# De proef gebruikt een WAL-veilige databasekopie en eigen opslag.
trial="$stage/trial"
if ! test -d "$trial"; then
    python3 "$stage/smoke.py" prepare "$live/storage/database.sqlite" "$trial"
    mkdir -p "$trial/storage/media" "$trial/storage/audio"
    mv "$trial/database.sqlite" "$trial/storage/database.sqlite"
    ln -s storage/database.sqlite "$trial/database.sqlite"
    install -m 600 "$live/.env" "$stage/src/.env"
    ln -s "$trial/storage" "$stage/src/storage"
    install -m 600 "$stage/runtime.env" "$trial/runtime.env"
    python3 - "$trial" <<'PY'
from pathlib import Path
import shutil, sys
root = Path('/srv/klonkt-dev/storage/media')
target = Path(sys.argv[1]) / 'storage/media'
for f in root.rglob('*'):
    if f.is_file() and not f.is_symlink() and f.suffix.lower() in {'.jpg', '.jpeg', '.png', '.webp'} and f.stat().st_size < 10*1024*1024:
        rel = f.relative_to(root)
        if any(part.startswith('.') for part in rel.parts):
            continue
        dest = target / rel
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(f, dest)
        print('Representative media copied into isolated trial')
        break
PY
fi
