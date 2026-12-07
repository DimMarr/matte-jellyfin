#!/bin/sh
# Build the release package TV OS installs (its App Store unpacks it into
# /data/apps/<id>): a tar.gz holding, at its root,
#
#   app.toml             the manifest (exec = "bin/tvos-jellyfin")
#   bin/tvos-jellyfin    the program, for x86-64 glibc
#   jellyfin-tile.png    the banner, Home's tile
#   jellyfin-icon.png    the icon
#   LICENSE
#
# its SHA-256 next to it, and tvos-package.toml: what the App Store reads
# in the latest release to find the package for its architecture (TV OS's
# docs/apps/package.md). Usage: tools/package.sh [target-triple]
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
install -D -m 0644 jellyfin-icon.png "$stage/jellyfin-icon.png"
install -D -m 0644 LICENSE "$stage/LICENSE"

mkdir -p dist
# Reproducible: fixed order, owner and times.
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime=@0 \
    -C "$stage" -cf - app.toml bin jellyfin-icon.png jellyfin-tile.png LICENSE | gzip -n -9 > "dist/$name.tar.gz"
(cd dist && sha256sum "$name.tar.gz" > "$name.tar.gz.sha256")

arch=${target%%-*}
id=$(sed -n 's/^id = "\(.*\)"$/\1/p' app.toml)
cat > dist/tvos-package.toml <<PACKAGE
# The package of this release, for TV OS's App Store (docs/apps/package.md).
format = 1
id = "$id"
version = "$version"

[[packages]]
arch = "$arch"
file = "$name.tar.gz"
size = $(stat -c %s "dist/$name.tar.gz")
sha256 = "$(cut -d' ' -f1 "dist/$name.tar.gz.sha256")"
PACKAGE
echo "dist/$name.tar.gz"
cat dist/tvos-package.toml
