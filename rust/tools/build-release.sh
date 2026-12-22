#!/usr/bin/env bash
# Broncodebuilds van Klonkt op dezelfde Linux-server één voor één uitvoeren.
set -euo pipefail

manifest=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)/Cargo.toml
lock_file=${KLONKT_BUILD_LOCK:-${XDG_CACHE_HOME:-$HOME/.cache}/klonkt/rust-build.lock}
mkdir -p -- "$(dirname -- "$lock_file")"

case "${1:-}" in
    '')
        build=(cargo build --manifest-path "$manifest" --release --locked -j 1)
        ;;
    --lld)
        build=(cargo rustc --manifest-path "$manifest" --release --locked -j 1
            --bin klonkt -- -C link-arg=-fuse-ld=lld -C link-arg=-Wl,--threads=1)
        ;;
    *)
        echo "Gebruik: $0 [--lld]" >&2
        exit 2
        ;;
esac

# Dezelfde lock voor alle Klonkt-checkouts van deze servergebruiker.
# De lock blijft vast tot Cargo en de linker helemaal klaar zijn.
exec 9>"$lock_file"
echo "Wachten op de gedeelde Klonkt-buildlock: $lock_file"
flock --exclusive 9
echo 'Buildlock verkregen; Klonkt vanuit broncode bouwen.'
"${build[@]}"
