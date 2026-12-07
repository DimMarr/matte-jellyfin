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
    target/debug/tvos-jellyfin --headless --data "$data/$1" --script "$2 shot:$out/$1.png"
}
shot home "library-demo home-demo right"
shot sign-in ""
shot users "server-demo"
shot quick-connect "server-demo code-demo"
shot films "library-demo down right"
shot film "library-demo down right ok"
shot search "library-demo down down down right search-demo down"
shot sort "library-demo down right up ok"
shot rail "library-demo down right right right right right right down"
shot show "library-demo down down right ok page-demo"
shot up-next "library-demo down next-demo"
