#!/bin/sh
# Build the release package TV OS installs (its Catalogue app unpacks it
# into /data/apps/<id>): a tar.gz holding, at its root,
#
#   app.toml             the manifest (exec = "bin/tvos-jellyfin")
#   bin/tvos-jellyfin    the program, for x86-64 glibc
#   jellyfin-tile.png    Home's tile
#   LICENSE
#
# and its SHA-256 next to it. Usage: tools/package.sh [target-triple]
set -eu
cd "$(dirname "$0")/.."
target=${1:-x86_64-unknown-linux-gnu}
version=$(tools/version.sh)
name="tvos-jellyfin-$version-$(echo "$target" | sed 's/-unknown//')"

cargo build --release --locked --target "$target"

# The box has glibc and libgcc_s, nothing more (no fontconfig, no OpenSSL):
# refuse a program that needs another shared library.
bin="target/$target/release/tvos-jellyfin"
extra=$(objdump -p "$bin" | awk '/NEEDED/ { print $2 }' | grep -Ev '^(libc|libm|libgcc_s|ld-linux-x86-64)\.so' || true)
if [ -n "$extra" ]; then
    echo "$bin needs libraries TV OS doesn't ship: $extra" >&2
    exit 1
fi

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
install -D -m 0644 app.toml "$stage/app.toml"
install -D -m 0755 "target/$target/release/tvos-jellyfin" "$stage/bin/tvos-jellyfin"
install -D -m 0644 jellyfin-tile.png "$stage/jellyfin-tile.png"
install -D -m 0644 LICENSE "$stage/LICENSE"

mkdir -p dist
# Reproducible: fixed order, owner and times.
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime=@0 \
    -C "$stage" -cf - app.toml bin jellyfin-tile.png LICENSE | gzip -n -9 > "dist/$name.tar.gz"
(cd dist && sha256sum "$name.tar.gz" > "$name.tar.gz.sha256")
echo "dist/$name.tar.gz"
cat "dist/$name.tar.gz.sha256"
