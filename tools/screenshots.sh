#!/bin/sh
# Render the README's screenshots headlessly, with the app's made-up server
# (src/demo.rs): no real server is ever asked.
set -eu
cd "$(dirname "$0")/.."
cargo build
out=docs/screenshots
data=$(mktemp -d)
trap 'rm -rf "$data"' EXIT
mkdir -p "$out"
shot() {
    target/debug/matte-jellyfin --headless --data "$data/$1" --script "$2 shot:$out/$1.png"
}
shot home "library-demo home-demo down down"
shot sign-in ""
shot users "server-demo"
shot quick-connect "server-demo code-demo"
shot films "library-demo right down"
shot film "library-demo right down ok pictures-demo"
shot search "library-demo right right right down search-demo down"
shot sort "library-demo right down up ok"
shot rail "library-demo right down right right right right right right"
shot show "library-demo right right down ok page-demo"
shot saga "library-demo saga-demo down right"
shot up-next "library-demo right next-demo"
