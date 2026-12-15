#!/bin/sh
# Render the app's PNGs from assets/*.svg: ui/jellyfin.png (512 px, the
# in-app logo, from jellyfin-rounded.svg) and jellyfin-tile.png (1280x720,
# the banner). Uses rsvg-convert when present, else ImageMagick.
# Usage: tools/art.sh
set -eu
cd "$(dirname "$0")/.."

render() { # render <svg> <width> <height> <png>
    if command -v rsvg-convert >/dev/null 2>&1; then
        rsvg-convert -w "$2" -h "$3" -o "$4" "$1"
    else
        magick -background none -density 384 -depth 8 "$1" -resize "${2}x${3}" "$4"
    fi
}

render assets/jellyfin-rounded.svg 512 512 ui/jellyfin.png
render assets/jellyfin-tile.svg 1280 720 jellyfin-tile.png
