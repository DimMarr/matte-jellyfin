<div align="center">

<img src="ui/jellyfin.png" alt="" width="96">

# Jellyfin for Matte

**Your own Jellyfin server's films and shows on a [Matte](https://github.com/RichardDorian/Matte) box, played with the system's player.**

[![CI](https://github.com/DimMarr/matte-jellyfin/actions/workflows/ci.yml/badge.svg)](https://github.com/DimMarr/matte-jellyfin/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/DimMarr/matte-jellyfin)](https://github.com/DimMarr/matte-jellyfin/releases/latest)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)
![Platform: Matte x86-64](https://img.shields.io/badge/platform-Matte%20x86--64-6B4FC8)

[Install](#install) · [Features](#features) · [Build](#build-it) · [Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md)

![The Films page: a grid of posters, one focused, one half watched, one watched](docs/screenshots/films.png)

</div>

Matte ships small: Files and Settings. Everything else is an app you
choose to install, and this is the one for [Jellyfin](https://jellyfin.org).
Pick your server, say who's watching, browse your films and
shows, and press OK: the system player takes it from there, at the film's
own refresh rate, in HDR if it has it, with its subtitles, audio tracks and
chapters.

## Install

On the box: open **App Store** on Home, pick **Jellyfin**, then **Install**.
Jellyfin is in Matte's own repository; on a box whose App Store doesn't
list it yet, add this repository in **App Store > Repositories**: type
`DimMarr/matte-jellyfin`. The App Store installs the latest release
(`ghcr.io/dimmarr/matte-jellyfin:latest`), checks its signature and puts it
on Home; it says when an update is out. **Remove** in the same place
uninstalls it.

Jellyfin runs sandboxed: in a container of its own, with only the network
and its own storage (Settings > Apps shows it under *Sandboxed apps*, with
the permission *The internet and your network*). Its releases are signed;
the box checks the signature at every install and every launch.

By hand, from a shell on the box:

```sh
matte-appctl install ghcr.io/dimmarr/matte-jellyfin:latest --repo matte-repo.toml
```

Moving from a version before 0.4 (an installed app, not sandboxed): your
sign-ins don't move to the sandboxed app. Sign in again once.

## Features

<table>
  <tr>
    <td><img src="docs/screenshots/servers.png" alt="Choose your server: the servers found on your network as big cards, and Enter an address"></td>
    <td><img src="docs/screenshots/profiles.png" alt="Who's watching: the server's users with their pictures, Other, and a Sign in with Quick Connect button under them"></td>
  </tr>
  <tr>
    <td align="center">Choose your server, found on your network…</td>
    <td align="center">…then who's watching</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/quick-connect.png" alt="Quick Connect: a six-digit code to enter on a phone"></td>
    <td><img src="docs/screenshots/picture.png" alt="Choose a picture: sixteen illustrated avatars in two rows, and Remove picture"></td>
  </tr>
  <tr>
    <td align="center">Or sign in with your phone (Quick Connect)</td>
    <td align="center">Choose your profile picture</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/home.png" alt="Home: a featured show full screen with Watch, and Continue watching along the bottom"></td>
    <td><img src="docs/screenshots/saga.png" alt="A collection's page: Resume the film in progress, the collection's films below"></td>
  </tr>
  <tr>
    <td align="center">Home: what was added last, and what you are watching</td>
    <td align="center">A collection, resumed where you are</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/film.png" alt="A film's page over its backdrop: year, length, rating, overview, Play and Mark as watched"></td>
    <td><img src="docs/screenshots/search.png" alt="Search: films and shows found as you type"></td>
  </tr>
  <tr>
    <td align="center">A film's page</td>
    <td align="center">Search films and shows</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/show.png" alt="A show's page: Resume S2 · E2, Mark as watched, its seasons"></td>
    <td><img src="docs/screenshots/up-next.png" alt="Up next: the next episode's still, name and overview, Starts in 10 s, Play now and Cancel"></td>
  </tr>
  <tr>
    <td align="center">A show, picked up where you are</td>
    <td align="center">The next episode, counted down</td>
  </tr>
</table>

- **Signing in**: servers on your local network are found for you, or
  type an address (one copied from a browser works). Then pick who's
  watching: each user of the server shows with their profile picture (or an
  initial), all at once when the server has answered. *Other* takes a
  user name and password typed on the system keyboard, and the *Sign in
  with Quick Connect* button under the users (when the server allows it)
  shows a code to approve from the Jellyfin app on a phone or computer.
- **Profile picture**: Account, *Change picture* picks one of sixteen
  illustrated avatars, or removes yours. It is offered when the server lets
  you change your own settings.
- **Servers and users**: several servers, several users on each. Rename a
  server in Account, Server settings, Rename; removing a server signs out
  all its users. The app reopens on the last server and user, unless you
  turn on *Ask who's watching at launch* or *Ask which server at launch*.
  An expired sign-in stays listed with *Sign in again*, and a server that
  doesn't answer, with nothing cached, shows *Not answering*. A server
  answering from a new address must be signed in to again.
- **Home**: the films and shows last added take turns full screen, with
  their backdrop and logo (Watch plays a film, opens a show), above
  *Continue watching*: films and episodes left in the middle, then the
  next episode of each show you follow.
- **Browsing**: the server's own libraries (films, shows, collections),
  each its own tab across the top, in your order; seasons and episodes, collections'
  films, with posters, progress bars and watched marks, sorted the way
  you like each library, with a letter rail to jump through long ones. Search across all of them.
  A show's page resumes it where you are in one press; anything can be
  marked watched or unwatched.
- **Playing**: direct play with the system player, which gets the title's
  overview and chapters, and plays the subtitles in the file. Where you
  stopped goes back to the server, so
  Jellyfin on your phone picks up there. When an episode ends, the next
  one (into the next season too) starts after a 10-second countdown you
  can cancel.
- **Home**: the server's *Next up* shows on Home's Up next row, and its
  cards start the episode.
- **Opened by other apps**: `tmdb://movie/<id>` plays that film from your
  server, `tmdb://show/<id>` opens that show, and
  `tmdb://show/<id>/<season>/<episode>` plays that episode, found by
  their TMDB ids.

**Your password and token.** The password is typed on the system's own
keyboard and only ever reaches this app, which sends it to your server and
keeps only the access token (in its own storage, in its sandbox, readable
by it alone).
The token travels in a header, never in a URL, and never appears in a log.
Plain HTTP is allowed only to a server on your home network, and the
sign-in page says *Not encrypted* when it is.

**Never converted**: a title plays as its file is, and the box's player
decides what it decodes; the server is never asked to transcode.

**Not yet**: Live TV, music, photos. Matte's sandbox doesn't
offer these yet, so the app doesn't either: subtitle files next to the
video, skipping the intro and credits, and following Reduce motion.

## Build it

You need Rust (see `rust-version` in [Cargo.toml](Cargo.toml)) and zstd.
The Matte crates (`matte-sdk`, `matte-http`, `matte-storage`, and
`matte-app-build` for the UI) are fetched from the Matte repository at the
commit `Cargo.toml` pins.

```sh
cargo test                  # unit tests, and screens rendered headless
tools/payload.sh            # payload-<arch>.tar.zst: the static program, the container's /
tools/screenshots.sh        # docs/screenshots/, from a made-up server
```

The app is an OCI artifact per architecture (x86_64 and aarch64):
[manifest.json](manifest.json) (its id, version, permissions and limits;
`payload.sh` sets its `arch`), `payload-<arch>.tar.zst`, its icon,
`jellyfin-icon.png`, and its banner, `jellyfin-tile.png`. An OCI index
lists both architectures, so one tag serves every box. A `vX.Y.Z` tag pushes, signs and publishes them
([release.yml](.github/workflows/release.yml)).

### Run it on a PC

On Matte's QEMU image (a Matte checkout next to this one; its
`tools/qemu-apps.py` shows how to boot it with a folder on a disk), packed
and signed with a development key:

```sh
tools/payload.sh
mkdir -p payload && tar --zstd -xf payload.tar.zst -C payload
matte-appctl keygen dev-key
matte-appctl pack manifest.json payload out/jellyfin --tag 0.0.1 \
  --key dev-key/key.pem --reference ghcr.io/dimmarr/matte-jellyfin \
  --icon jellyfin-icon.png --banner jellyfin-tile.png
```

Then, on the image: `matte-appctl install oci:<dir>/jellyfin:0.0.1 --repo <repo.toml>`
(a repository file with `dev-key/key.pub`), open it from Home, and read
`matte-appctl logs dev.dimmarr.jellyfin`.

Or on its own, headless, with the made-up server:

```sh
cargo run -- --headless --data /tmp/jf --script "library-demo right ok shot:/tmp/film.png"
```

## How it works

The app runs sandboxed: its own process in a container, reaching the system
only through Matte's Varlink APIs (the UI, the player, Home's rows, toasts),
and drawing its UI with Slint into buffers the shell maps
([Matte apps](https://github.com/RichardDorian/Matte/tree/main/docs/apps)).
`src/platform.rs` is Matte's own, unchanged; `src/system/` is the app's
handle on the system, and runs it headless for tests and screenshots.
`src/nav.rs` moves the focus, `src/api.rs` talks to the server,
`src/session.rs` keeps the servers and tokens, and `src/next_up.rs`
publishes Home's row. Every request runs on a worker thread. The design
choices (direct play only, where the token goes, when HTTP is allowed) are
in Matte's [decision 0024](https://github.com/RichardDorian/Matte/blob/main/docs/decisions/0024-jellyfin.md).

## License

[GPL-3.0-or-later](LICENSE), like Matte.

The logo and tile are adapted from the Jellyfin logo by the Jellyfin
project, under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/)
(see [assets/](assets/README.md)). This app isn't made or endorsed by the
Jellyfin project.
