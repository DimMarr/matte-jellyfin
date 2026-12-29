# Changelog

All notable changes to this app are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions
follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Several versions of a film (or of an episode) can be played: when the
  server has more than one file for it (4K and 1080p, a director's cut…),
  its page has a *Version* button, which lists them with their quality,
  length and size. The first plays unless another is chosen, as in
  Jellyfin; the choice is kept until the app closes. The page's labels,
  audio, subtitles and chapters are those of the version chosen.

## [0.8.1] - 2026-12-28

### Added

- A square icon, which Matte shows in Settings and beside the app's
  notifications. The tile on Home is unchanged.

### Changed

- Works with Matte builds that open apps with intents (Matte 401562a):
  there, earlier versions close as soon as they are opened. Older Matte
  builds refuse to install this version, and need an earlier one.

## [0.8.0] - 2026-12-22

### Changed

- Works with Matte builds that name their interfaces `dev.mattetv.*`
  (Matte fee98d5): there, earlier versions closed as soon as they were
  opened. Older Matte builds, which still use `org.matte.*`, need an
  earlier version of the app.

## [0.7.0] - 2026-12-21

### Added

- `tmdb://` URIs open titles of your server by their TMDB id (#91):
  `tmdb://movie/<id>` plays the film from where it was left,
  `tmdb://show/<id>` opens the show (`tmdb://tv/<id>` too), and
  `tmdb://show/<id>/<season>/<episode>` plays the episode, or opens the
  show when the server hasn't got it. A title the server hasn't got is
  said so. Servers 10.9 to 10.11 take no TMDB id in a search, so the
  app looks through the ids of the titles that have one.

### Removed

- The server is no longer asked to convert anything: every title plays
  as its file is, and the box's player decides what it can decode. The
  app had its own list of the codecs it thought the box decoded, sent to
  the server as a device profile (`PlaybackInfo`); the list was wrong
  (TrueHD, which the box decodes and can pass through over HDMI, was
  converted to 5.1 AC-3 or E-AC-3, losing Atmos) and is gone, with the
  "Plays with the sound converted by the server" line under Play.
  Transcoding no longer needs to be allowed for the user on the server.

## [0.6.0] - 2026-12-15

### Added

- A title's page says more: its rating, the community's score and the
  critics', its genres and director, labels for the file (4K, HDR10,
  Dolby Vision, 5.1, Atmos) and the languages of its audio and subtitles.
- A film or episode whose file has audio or video the box can't decode
  says so under Play ("Plays with the sound converted by the server
  (DTS-HD MA audio)").
- Files the box can't decode are converted by the server instead of
  refused: the app asks it (`PlaybackInfo`) how to play each title for this
  box, and plays its converted stream when the file can't go as it is. The video
  is copied when the box takes it, so a DTS-HD or TrueHD sound alone is
  converted. The server is told it is a transcode and is asked to stop
  converting when playback ends. Needs transcoding allowed for the user
  on the server.
- A title starts with the audio and subtitles your Jellyfin settings ask
  for (preferred languages, the subtitle mode, "play default audio
  track"), instead of whatever the file flags: pick French subtitles and
  English audio once in Jellyfin and a multi-language file starts that
  way. The two-letter and three-letter codes of a language are the same
  (fre and fra, ger and deu).
- An "Audio & subtitles" button on a film or episode's page lists the
  file's sounds and subtitles (with Off), checks the ones in use, and
  keeps your choice for that title until the app closes. Play and Resume
  use it. Subtitle files next to the video are offered too.
- The cast and crew of a film or an episode, as photos under its buttons;
  a show has a "Cast & crew" button. OK on a person opens their films and
  shows on the server.
- Favorites: a Favorite button (its heart filled when it is one) on a film,
  show, episode or collection's page, a heart on the poster of each
  favorite, and a Favorites row on Home.
- A library's bar is now "Sort & filter": besides the sort, it filters
  the titles by Unwatched, Favorites, 4K, genre and decade, and says how
  many match. The filters are kept for each library, and the letter rail
  follows them. (There is no HDR filter: Jellyfin can't filter by it.)
- A season's episodes show their still, "E5 · Name", runtime and air date,
  and the focused one shows its title, air date and overview above.
- Search finds episodes, people and collections too, besides films and
  shows: one row for each kind that has results (up to 24 of each), with
  an episode's still captioned "Show · S1 · E2". OK opens its page.
- Films left in the middle are on TV OS's Up next row too, with the
  episodes, most recently played first, saying how long is left ("42 min
  left").
- Where playback stopped is kept when the server couldn't be told (the
  Wi-Fi dropped at the end of a film), and told at the next start or the
  next report that goes through, unless the title was played since on
  another device.

### Changed

- "Play from the beginning" is now "Start over", so that a page's buttons
  fit on the screen with Audio & subtitles and Favorite.

## [0.5.0] - 2026-12-15

### Added

- Servers are found on your local network: "Choose your server" shows
  them as big cards, with "Enter an address" for any other.
- "Who's watching?": several users per server, with their profile
  pictures (or an initial on a colour), and "Other".
- Change your profile picture from a bank of sixteen illustrated avatars
  (Account, Change picture), or remove it. Offered when the server lets
  you change your own settings.
- Servers can be renamed (Account, Server settings, Rename). Removing a
  server signs out all its users.
- The app reopens on the last server and user used. Two settings ask at
  launch instead: "Ask who's watching at launch" and "Ask which server at
  launch".

### Changed

- "Who's watching?" appears complete, once the server has answered, rather
  than gaining cards as they come; "Other" stays last.
- Quick Connect is a separate "Sign in with Quick Connect" button under
  the users, with a line saying where to approve it, rather than a card.
- New app logo: the original Jellyfin shapes in white on Matte's purple
  gradient.
- Account moved to an avatar at the top right of the library.
- An expired sign-in keeps the user listed with "Sign in again". An
  unreachable server with nothing cached shows "Choose your server",
  marked "Not answering".

### Security

- A server answering from a new address must be signed in to again, and
  saved servers always open their saved address.

## [0.4.5] - 2026-12-13

### Changed

- Pictures are kept on the box: posters, stills, backdrops and logos
  show at once on the next launch instead of loading again, and a
  picture changed on the server is fetched anew.
- A picture that failed to load because of the network or a busy server
  is asked for again a few seconds later, then less and less often,
  instead of staying blank until the app is relaunched.
- A tile whose picture is on its way stays plain instead of showing the
  film placeholder for a moment, and Home's title waits for its logo
  instead of being replaced by it.
- Pictures that arrive together are drawn together, in one redraw.

### Fixed

- serde_json updated to 1.0.157, which fixes RUSTSEC-2026-0649, 0650 and
  0659, and serde to 1.0.230, off yanked releases.

## [0.4.4] - 2026-12-11

### Added

- An aarch64 build, for Matte's Raspberry Pi boxes. Each release now
  publishes one artifact per architecture and an OCI index of both as its
  version and `latest`, so a box installs its own. A box needs a Matte
  that reads that index (RichardDorian/Matte#124); older ones can't
  install or update the app from this release on.

## [0.4.3] - 2026-12-11

### Changed

- TV OS is now Matte, and the app follows its new names: the `matte-*`
  crates, the `@matte` Slint library, the `vnd.matte.*` media types of the
  release and `matte-repo.toml` for this repository. A Matte box only
  finds and installs the app under these names; a box still on TV OS
  keeps the version it has.
- The project is now `DimMarr/matte-jellyfin`, and so are its binary and
  its image, `ghcr.io/dimmarr/matte-jellyfin` (the old links redirect).

## [0.4.2] - 2026-12-08

### Changed

- A new look, after the Apple TV app's. The sections are tabs across the
  top; libraries and search are wide grids of posters, six across.
- Home is as TV OS's own: the films and shows last added (eight at most)
  take turns full screen above Watch, with their backdrop and logo, and
  one row, *Continue watching*, has what was left in the middle (films
  and episodes) then the next episode of each show. Home fits on one
  screen.
- A title's page shows its backdrop full screen, its buttons side by
  side, and its seasons, episodes or films on a shelf below: buttons and
  rows no longer overlap.

### Fixed

- An episode's backdrop is its show's (Jellyfin 10.11 left it out).
- Backdrops and posters that were on their way when the app came back,
  or that failed once, load again instead of staying blank.
- Backdrops shown lately come back at once, without being fetched again.

## [0.4.1] - 2026-12-08

### Added

- Home's featured banner shows the films and shows last added to the
  server and not watched yet, full screen with their backdrop, logo,
  year, genres, runtime or seasons, rating and overview. Watch plays a
  film from where it was left, or opens a show on its page.

### Changed

- The package on ghcr.io has a description, a version, its license and a
  link to this repository (OCI annotations).

## [0.4.0] - 2026-12-08

### Changed

- Jellyfin is a sandboxed app (TV OS decisions 0035 to 0040): an OCI
  artifact on ghcr.io, signed with cosign, run in a container of its own
  with only the network. The App Store installs it from
  `ghcr.io/dimmarr/tvos-jellyfin`; `tvos-repo.toml` is format 2.
- Sign-ins from an earlier version don't move to the sandboxed app: sign in
  again once.

### Removed

Until TV OS's sandbox offers them:

- Subtitle files next to the video (the subtitles in the file still play).
- Skipping the intro, credits and recaps.
- Following Reduce motion.
- Moving several rows at once while a key is held.

## [0.3.1] - 2026-12-07

### Added

- A square icon, which TV OS now asks every app for: beside the app's
  notifications and in Settings > Apps.

### Fixed

- Posters, stills and the logo are no longer jagged: each picture is scaled
  with filtering to the size it is drawn at, in the screen's pixels.

## [0.3.0] - 2026-12-07

### Added

- **Home**, the first section: *Continue watching* (films and episodes
  left in the middle; OK resumes), *Next up* (OK plays the next
  episode) and *Recently added in* each library (OK opens the page).
  Empty rows aren't shown; each row keeps the card it was left on.
  Home is fetched again after playback.
- Subtitle files next to the video (`.srt`, `.ass`, `.vtt`) are offered
  in the player's Subtitles panel with the file's own tracks; a forced
  or default one is picked as the server says.
- *Skip intro*, *Skip recap*, *Skip credits*… while playing through a
  part the server knows (Jellyfin 10.10's media segments, from its own
  detection or the Intro Skipper plugin): OK jumps to its end. Older
  servers have none, so no button.
- A letter rail (# A–Z) right of a library sorted by name: Right from
  a row's last poster reaches it on that poster's letter, OK goes to
  the first title of the letter chosen. Holding Up or Down moves a
  screen of posters at a time.
- A library can be sorted by name, date added, release date, rating,
  runtime or at random, from the *Sort* bar above its posters (Up from
  the first row). OK on the sort in use turns it around. Each library
  keeps its own sort on this box.
- When an episode plays to the end, the next one (the next season's
  first after a season's last) starts after a 10-second countdown that
  shows what it is: *Play now* starts it at once, *Cancel* or Back stays
  on the page. Nothing starts after a show's last episode. With Reduce
  motion on, the countdown is only the number.
- A show's page starts with the episode to watch: *Resume S2 · E5*,
  *Play S1 · E1*, or *Play again* once all were seen (the server's Next
  up for that show). A season's page does the same within the season.
- *Mark as watched* / *Mark as unwatched* on the page of a film, an
  episode, a season or a show (a season or a show is asked first). Marks,
  counts, the show's first button and Home's Next up follow.

### Changed

- The app opens on Home. Back from the sections is labelled *TV OS*
  (it leaves for the system's Home screen).
- The sections are the server's own libraries, in the user's order
  ("Films", "Kids' films", "Anime"...), each with only its titles, then
  Search and Account. Film, show, collection and mixed libraries are
  listed; music, photos and live TV are left out until the app plays
  them. A collection opens on its films. The libraries are kept between
  starts, so the sections show before the server answers.
- An episode in a season's list opens its page (Play, Resume, Mark as
  watched) instead of playing at once; the season's first button plays
  the next one to watch.
- The sign-in, each library's sort and Home's *Next up* stills are kept
  in TV OS's LocalStorage; the player's posters and the libraries shown
  at start in its CacheStorage, which TV OS may empty when it needs room
  (Settings > Apps > Jellyfin shows both and can clear them). The sign-in
  is in a folder only the app can open. The sign-in and sorts of an
  earlier version are moved over: nobody is signed out by the update.

### Fixed

- A title that can't be played says why, naming its audio or video
  format when that is what the box can't decode, and the server keeps
  where the viewer was instead of hearing it stopped at 0.

## [0.2.0] - 2026-12-06

### Changed

- The app's id is now `dev.dimmarr.jellyfin` (it was `tvos.jellyfin`:
  `tvos.` is for TV OS's own apps). TV OS sees it as another app: remove
  `tvos.jellyfin` from the App Store, install this one, and sign in again.

### Added

- Each release publishes `tvos-package.toml`, through which TV OS's App
  Store finds the package, and the repository has a `tvos-repo.toml`, so
  `DimMarr/tvos-jellyfin` can be added as an App Store repository.

## [0.1.0] - 2026-12-06

First release as an app of its own, installed from TV OS's Catalogue
(it was part of TV OS until then).

### Added

- Sign in to a Jellyfin server: its address (copied from a browser works
  too), then a user from the server's list, a user name and password, or
  Quick Connect with a code entered on a phone.
- Several servers, each with its own user; signing out asks first.
- Films and shows, with posters, progress and watched marks; a show's
  seasons and episodes; the films of collections.
- Search across films and shows.
- Playback with TV OS's system player, which gets the title's overview and
  chapters; where playback stopped is reported back to the server.
- The server's *Next up* on Home's Up next row; its cards open the episode
  (`jellyfin://item/<id>`).
- Plain HTTP only to the home network; a refused certificate is told
  apart from a server that doesn't answer.

[Unreleased]: https://github.com/DimMarr/matte-jellyfin/compare/v0.8.1...HEAD
[0.8.1]: https://github.com/DimMarr/matte-jellyfin/compare/v0.8.0...v0.8.1
[0.8.0]: https://github.com/DimMarr/matte-jellyfin/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/DimMarr/matte-jellyfin/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/DimMarr/matte-jellyfin/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/DimMarr/matte-jellyfin/compare/v0.4.5...v0.5.0
[0.4.5]: https://github.com/DimMarr/matte-jellyfin/compare/v0.4.4...v0.4.5
[0.4.4]: https://github.com/DimMarr/matte-jellyfin/compare/v0.4.3...v0.4.4
[0.4.3]: https://github.com/DimMarr/matte-jellyfin/compare/v0.4.2...v0.4.3
[0.4.2]: https://github.com/DimMarr/matte-jellyfin/compare/v0.4.1...v0.4.2
[0.4.1]: https://github.com/DimMarr/matte-jellyfin/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/DimMarr/matte-jellyfin/compare/v0.3.1...v0.4.0
[0.3.1]: https://github.com/DimMarr/matte-jellyfin/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/DimMarr/matte-jellyfin/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/DimMarr/matte-jellyfin/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/DimMarr/matte-jellyfin/releases/tag/v0.1.0
