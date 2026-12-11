#!/bin/sh
# Build the payload of the app's OCI artifact (Matte's
# docs/apps/oci-publishing.md): the container's / holds only
# app/bin/matte-jellyfin, built static (no libc, no library in the
# container). Writes payload.tar.zst; manifest.json is the artifact's
# config and jellyfin-tile.png its banner. Usage: tools/payload.sh
set -eu
cd "$(dirname "$0")/.."
target=x86_64-unknown-linux-gnu
RUSTFLAGS="-C target-feature=+crt-static" cargo build --release --locked --target "$target"
bin="target/$target/release/matte-jellyfin"
if objdump -p "$bin" | grep -q NEEDED; then
    echo "$bin needs shared libraries: a payload has none" >&2
    objdump -p "$bin" | grep NEEDED >&2
    exit 1
fi
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
# The container's /: the app runs as its own user, who must enter it.
chmod 0755 "$stage"
install -D -m 0755 "$bin" "$stage/app/bin/matte-jellyfin"
# Reproducible: fixed order, owner and times.
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime=@0 -C "$stage" -cf - . | zstd -q -19 -f -o payload.tar.zst
echo payload.tar.zst
