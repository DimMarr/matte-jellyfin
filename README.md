<div align="center">

<img src="ui/jellyfin.png" alt="" width="96">

# Jellyfin for TV OS

**Your own Jellyfin server's films and shows on a [TV OS](https://github.com/RichardDorian/tvos) box, played with the system's player.**

[![CI](https://github.com/DimMarr/tvos-jellyfin/actions/workflows/ci.yml/badge.svg)](https://github.com/DimMarr/tvos-jellyfin/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/DimMarr/tvos-jellyfin)](https://github.com/DimMarr/tvos-jellyfin/releases/latest)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)
![Platform: TV OS x86-64](https://img.shields.io/badge/platform-TV%20OS%20x86--64-6B4FC8)

[Install](#install) · [Features](#features) · [Build](#build-it) · [Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md)

![The Films page: a grid of posters, one focused, one half watched, one watched](docs/screenshots/films.png)

</div>

TV OS ships small: Files and Settings. Everything else is an app you
choose to install, and this is the one for [Jellyfin](https://jellyfin.org).
Sign in once with the remote (or with your phone), browse your films and
shows, and press OK: the system player takes it from there, at the film's
own refresh rate, in HDR if it has it, with its subtitles, audio tracks and
chapters.

## Install

On the box: open **App Store** on Home, pick **Jellyfin**, then **Install**.
Jellyfin is in TV OS's own repository; on a box whose App Store doesn't
list it yet, add this repository in **App Store > Repositories**: type
`DimMarr/tvos-jellyfin`. The App Store installs the latest release, checks
its SHA-256 and puts it on Home; it says when an update is out. **Remove**
in the same place uninstalls it.

By hand (a box without the App Store, or a version of your own): download
`tvos-jellyfin-<version>-x86_64-linux-gnu.tar.gz` and its `.sha256` from the
[latest release](https://github.com/DimMarr/tvos-jellyfin/releases/latest),
then, on the data partition:

```sh
sha256sum -c tvos-jellyfin-*.tar.gz.sha256
mkdir -p apps/dev.dimmarr.jellyfin
tar -xzf tvos-jellyfin-*.tar.gz -C apps/dev.dimmarr.jellyfin
```

Restart the box: Jellyfin is on Home.

## Features

<table>
  <tr>
    <td><img src="docs/screenshots/users.png" alt="Who's watching: the server's users, Use your phone, Type a user name and password"></td>
    <td><img src="docs/screenshots/quick-connect.png" alt="Quick Connect: a six-digit code to enter on a phone"></td>
  </tr>
  <tr>
    <td align="center">Pick a user of the server…</td>
    <td align="center">…or sign in with your phone (Quick Connect)</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/film.png" alt="A film's page: poster, year, length, rating, overview and Play"></td>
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

- **Signing in**: the server's address (one copied from a browser works),
  then a user from its list, a user name and password typed on the system
  keyboard, or Quick Connect. Several servers, each with its own user.
- **Home**: continue watching, next up, and what is new in each library.
- **Browsing**: the server's own libraries (films, shows, collections),
  each its own section in your order; seasons and episodes, collections'
  films, with posters, progress bars and watched marks, sorted the way
  you like each library, with a letter rail to jump through long ones. Search across all of them.
  A show's page resumes it where you are in one press; anything can be
  marked watched or unwatched.
- **Playing**: direct play with the system player, which gets the title's
  overview, chapters, subtitle files and the parts to skip (intro,
  credits). Where you stopped goes back to the server, so
  Jellyfin on your phone picks up there. When an episode ends, the next
  one (into the next season too) starts after a 10-second countdown you
  can cancel.
- **Home**: the server's *Next up* shows on Home's Up next row, and its
  cards start the episode.

**Your password and token.** The password is typed on the system's own
keyboard and only ever reaches this app, which sends it to your server and
keeps only the access token (in its LocalStorage, readable by it alone).
The token travels in a header, never in a URL, and never appears in a log.
Plain HTTP is allowed only to a server on your home network, and the
sign-in page says *Not encrypted* when it is.

**Not yet**: transcoding (what the box can't decode is refused, nothing is
converted on the server), Live TV, music, photos.

## Build it

You need Rust (see `rust-version` in [Cargo.toml](Cargo.toml)). The TV OS
SDK (`tvos-app`, `tvos-http`) is fetched from the TV OS repository at the
commit `Cargo.toml` pins.

```sh
cargo test                  # unit tests, and screens rendered headless
tools/package.sh            # dist/tvos-jellyfin-<version>-x86_64-linux-gnu.tar.gz + .sha256
tools/screenshots.sh        # docs/screenshots/, from a made-up server
```

### Run it on a PC

Inside TV OS's desktop session (a TV OS checkout next to this one), with
this app as an installed app:

```sh
cargo build
mkdir -p ~/tvos-apps/dev.dimmarr.jellyfin/bin
cp app.toml jellyfin-tile.png ~/tvos-apps/dev.dimmarr.jellyfin/
cp target/debug/tvos-jellyfin ~/tvos-apps/dev.dimmarr.jellyfin/bin/
cd ../tvos && TVOS_APPS_DIRS=$PWD/src/apps:$HOME/tvos-apps just run-desktop
```

Or on its own, headless, with the made-up server:

```sh
cargo run -- --headless --data /tmp/jf --script "library-demo right ok shot:/tmp/film.png"
```

## How it works

The app is its own process, started by the TV OS shell and drawing its UI
with Slint into memory the shell shares with it
([TV OS apps](https://github.com/RichardDorian/tvos/tree/main/docs/apps)).
`src/nav.rs` moves the focus, `src/api.rs` talks to the server,
`src/session.rs` keeps the servers and tokens, and `src/next_up.rs`
publishes Home's row. Every request runs on a worker thread. The design
choices (direct play only, where the token goes, when HTTP is allowed) are
in TV OS's [decision 0024](https://github.com/RichardDorian/tvos/blob/main/docs/decisions/0024-jellyfin.md).

## License

[GPL-3.0-or-later](LICENSE), like TV OS.

The logo and tile are adapted from the Jellyfin logo by the Jellyfin
project, under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/)
(see [assets/](assets/README.md)). This app isn't made or endorsed by the
Jellyfin project.
