# Sign-in, servers, users and the new logo: design

Date: 2026-12-14. Status: awaiting the owner's approval.

## Intent

The app works, but signing in looks and feels like a settings list: type an
address with the remote, then pick from rows. The owner wants the sign-in
journey and its look rebuilt so it feels like a TV app (Netflix, Jellyfin on
the web), wants a household to share the box (several users on one server,
several servers), and wants the app's art to match Matte's own apps.

Success: on a fresh box, the viewer opens Jellyfin, sees the servers on
their network as cards, picks one, picks their face, and is in, typing
nothing unless a password is needed. Later, anyone in the house switches to
their own profile from the photo in the top-right corner.

## Goals

1. **Logo.** Jellyfin's own shapes (the outer arch and the inner triangle,
   unchanged), solid white, on the app's purple `#6B4FC8` with the slight
   vertical gradient Matte's system apps use (`../matte/tools/app-art.py`:
   same hue, lighter at the top, darker at the bottom). Replaces the glossy
   art everywhere: Home's tile (`jellyfin-tile.png`), the icon, the in-app
   logo (`ui/jellyfin.png`: setup screen and header).
2. **Server discovery.** Jellyfin servers on the local network are found
   automatically (Jellyfin's UDP discovery on port 7359) and offered as
   cards. Typing an address stays possible.
3. **New sign-in screens, direction A (chosen by the owner).**
   - *Choose your server*: one card per server, known and discovered, plus
     an "Enter an address" card.
   - *Who's watching?*: one round avatar per user (the Jellyfin profile
     picture, or the first letter on a colour), plus an "Other" avatar
     (type a name), always last. Under the row, a "Sign in with Quick
     Connect" button captioned "Approve this TV from the Jellyfin app on
     your phone or computer.", then the server's name and "change server".
     The row shows "Loading…" until the server's public users answer, so
     no card appears late.
   - Typing (address, user name, password, server name) uses the system
     keyboard, as today.
4. **Account in the top right.** Account is no longer a tab. The tabs stay
   centred (libraries, Search); the signed-in user's avatar sits in the
   top-right corner, with their name and the server's name beside it.
   Up then Right reaches it; OK opens the Account panel.
5. **Account panel** (rows, the current list style): Switch user, Switch
   server, *Ask who's watching at launch* (switch), *Ask which server at
   launch* (switch), Server settings (rename, remove), Sign out.
6. **Several users per server**, each keeping their own sign-in (token), so
   switching to a password-protected profile already signed in needs no
   password.
7. **Named servers.** Each server can be renamed; the name defaults to the
   one the server gives itself.
8. **Defaults and "ask at launch" (owner's decision: the last one used
   wins).** The default server is the last server used, and on each server
   the default user is the last user used there. With the switches off (the
   default), the app opens where it was left: the last server, as the last
   user. With *Ask which server* on and more than one server, launch shows
   *Choose your server*; with *Ask who's watching* on and more than one
   signed-in user on the server, launch shows *Who's watching?*, the last
   user focused. There is no separate "make default" setting.

## Non-goals

- No PIN or parental lock per profile; Jellyfin's own parental settings
  still apply per user.
- No editing of Jellyfin profiles (name, picture) from the app.
- No discovery beyond the local broadcast domain (no mDNS, no remote
  directory).
- No change to playback, browsing or Home's Next up beyond following the
  user in use.

## Anti-goals

- Signing anyone out on update: sessions saved by 0.4.x must carry over.
- A token ever readable outside the app's private store, or printed in logs.
- The sign-in screens waiting on the network: discovery and avatars load in
  the background, the screen is usable at once.
- A wall of rows again: the pickers are cards and avatars, not lists.

## Constraints

- Matte sandbox (`../matte/docs/decisions/0037-app-sandbox.md`): with the
  `network` permission the app shares the host network namespace and may
  open `AF_INET` sockets. A UDP broadcast with `SO_BROADCAST` must be
  checked on a real box (or the x86_64 image) early; if seccomp refuses it,
  discovery falls back to nothing found and the address card.
- Slint software renderer, TV remote only (arrows, OK, Back): every screen
  must be fully usable with focus moves; no pointer.
- `src/main.rs` is 3.4k lines; new screens should live in new modules and
  `ui/*.slint` files rather than grow it further.
- Session storage stays in the private 0700 store (`src/session.rs`),
  written whole or not at all.
- Headless mode (`--headless`, `tests/render.rs`, `--script`) and demo mode
  (`src/demo.rs`) must keep working and must be able to show the new
  screens without a network (demo servers and users).
- Art licence: the Jellyfin mark is CC BY-SA 4.0; `assets/README.md` keeps
  the attribution and states the new changes (white, flat background).

## Approaches considered

For the look of the sign-in screens, three directions were mocked up:

- **A. Big cards and avatars** (chosen). Most visual, one press per step,
  shows profile pictures. Costs new Slint components and a 2D focus grid.
- **B. Title on the left, list on the right.** The current rows restyled,
  close to Matte's Settings app. Cheapest, scales to many entries, but does
  not answer the "it looks like a settings list" complaint. Kept for the
  Account panel and the server settings only.
- **C. Step-by-step guide** with progress dots. Very guided the first time,
  but more screens, and heavy for adding a second user later.

For the data, the alternative to extending `Session` was a separate store
per server; rejected, since one file written whole keeps defaults and
switches consistent and the migration simple.

## Design

### Data (`src/api.rs`, `src/session.rs`)

```text
Session {
    device_id,
    servers: Vec<SavedServer>,      // order = order of the cards
    last_server: Option<String>,    // SavedServer.id: the default at launch
    ask_server: bool,               // default false
    ask_user: bool,                 // default false
}
SavedServer {
    id,          // Jellyfin's server Id (from /System/Info/Public); url if missing
    url,
    name,        // the server's own name
    label: Option<String>,   // the viewer's name for it
    users: Vec<User>,        // signed-in users, each with its token
    last_user: Option<String>,    // User.id: this server's default at launch
}
User { id, name, token, image_tag: Option<String> }
```

- Migration: `Session` deserialises the 0.4.x shape (`server`, `user`,
  `others`) and converts it: each server becomes a `SavedServer` with its
  one user as `last_user`; the one in use becomes `last_server`. The old fields are no longer written. Unit tests cover a 0.4.5
  file and the older `jellyfin.json` path.
- Every switch of user or server (and every sign-in) updates
  `last_user` / `last_server` and saves. Removing the last one used falls
  back to the next in order (servers) or the first signed-in user (users).
- Sign out removes that user (revoking its token, as today) and leaves the
  others signed in.

### Discovery (new `src/discovery.rs`)

- Sends `Who is JellyfinServer?` to `255.255.255.255:7359` from an
  ephemeral UDP socket with `SO_BROADCAST`, collects JSON replies
  (`Address`, `Id`, `Name`) for about 2 s, resends once.
- Runs on a worker thread when *Choose your server* opens, and again on a
  "Search again" press; results arrive through `later()`, deduplicated by
  `Id` against saved servers (a saved server found again shows "found").
- A discovered address is then checked as typed addresses are
  (`Api::server()`), so certificate and port handling stay in one place.
- Headless: no socket; demo mode returns fixed servers.

### Screens and navigation

- New `Place` values or `Over` screens for *Choose your server* and *Who's
  watching?*; `Nav` gains a horizontal card index for them (Left/Right
  across cards, OK opens, Back goes to the previous step or closes).
- *Choose your server*: saved servers first (label or name, address,
  avatar-less card), then discovered ones not saved, then "Enter an
  address". OK on a saved server goes to *Who's watching?* (or straight in
  when only one user and asking is off); on a new one, it connects, then
  shows *Who's watching?* with the server's public users.
- *Who's watching?*: signed-in users of the server first, then the server's
  public users not yet signed in, then "Other" (type a name); the Quick
  Connect button sits under the row when the server allows it. A signed-in user goes straight in; a
  new one with a password opens the keyboard; Quick Connect keeps today's
  code screen, restyled.
- Header (`ui/browse.slint`): `sections` loses Account; a new avatar button
  at the top right, focusable from the tab row with Right past the last
  tab. `Nav::account()` and every place that assumes Account is the last
  section are updated.
- Account panel: rows as today, over the library. Rename opens the system
  keyboard pre-filled with the label or name; an empty name resets to the
  server's own.
- Launch (`launched()`): resolve the server (the last used, or *Choose
  your server* if asked and several), then the user (the last used, or *Who's
  watching?* if asked and several). With no server, *Choose your server*;
  with a server and no user, *Who's watching?*.
- Switching user or server reloads like today's `use_server`: forget,
  reset nav, load views, and refresh Home's Next up for the new user.

### Avatars

- `GET /Users/{id}/Images/Primary?tag=…&fillWidth=…` through the existing
  picture workers and on-disk cache (`src/pictures.rs`), as a new `Pic`
  kind, cropped to a circle in Slint (clip with border-radius).
- Public users come with `Id` and `PrimaryImageTag` from `/Users/Public`;
  `PublicUser` gains both. A signed-in user's tag is refreshed from
  `/Users/Me` on launch.
- No picture: the first letter on a colour picked from the user id, from a
  fixed palette that reads on Graphite.

### Logo (`assets/`, `ui/`, root)

- `assets/jellyfin.svg` (icon, 512×512) and `assets/jellyfin-tile.svg`
  (banner, 1280×720): the original mark's two paths, filled white, centred,
  sized as `app-art.py` sizes glyphs (300 px on the icon, about 271 px on
  the banner), on the gradient of `#6B4FC8`.
- Rendered with `rsvg-convert` to `ui/jellyfin.png` and
  `jellyfin-tile.png`; a small `tools/art.sh` documents the command.
- In the header the icon is drawn with rounded corners.

### Calls made after the builder check (the designer's, not the owner's)

- **Account panel** is an `Over` entry opened from the avatar; Back closes
  it and focus returns to the avatar.
- **Top right on the sign-in screens:** nothing; the avatar only exists
  once a user is in.
- **Expired or revoked token:** the server answers 401 for a saved user:
  that user's token is dropped (kept in the list, marked "Sign in again"),
  and picking them opens the password keyboard (or Quick Connect). A flash
  says why.
- **Unreachable saved server:** its card stays, marked "Not answering"; OK
  retries. At launch, an unreachable last-used server shows *Choose your
  server* with that message instead of an empty library.
- **Server identity:** after any successful `Api::server()`, the server's
  `Id` is stored. A saved entry without an `Id` (from 0.4.x) whose url
  matches gets the `Id` filled in, never duplicated. A saved server found by
  discovery at a new address (same `Id`) has its url updated.
- **"Other":** as today: the system keyboard for the name, then for the
  password (an empty password is tried when the user has none). Quick
  Connect is offered whenever the server allows it, first sign-in included.
  A server with no public users shows only "Other" (and Quick Connect).
- **Profile picture:** the Account panel has a "Change picture" row when
  the user may change it (`Policy.IsAdministrator` or
  `Policy.EnableUserPreferenceAccess`, read from `GET /Users/{id}`). It
  opens "Choose a picture": a grid of 16 original illustrated avatars, plus
  "Remove picture" when the user has one. The picture is uploaded to the
  server (`POST /UserImage`, falling back to `/Users/{id}/Images/Primary`),
  so Jellyfin's other apps show it too.
- **Delivery:** one release, 0.5.0, built as separate PRs in this order:
  logo, data and migration, discovery, screens.

## Left to the builder

- Exact Slint component split, sizes, spacing and focus visuals, within
  Matte's theme (Graphite ground, white focus, `radius-tile`).
- Whether the pickers are `Place` values or `Over` entries.
- The avatar colour palette and discovery timeouts.
- Wording of rows and descriptions (English, the app's tone).
- Screenshots for README (`tools/screenshots.sh`) and the CHANGELOG entry.

## Risks

- UDP broadcast refused by the sandbox: checked first; the address card
  stays the fallback.
- Focus model: `Nav` is shared by every screen; the top-right avatar and
  card rows need tests in `nav.rs` like the existing ones.
- Migration: covered by tests on saved files from 0.4.5.
