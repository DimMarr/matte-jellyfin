# Sign-in, servers, users and logo Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Rebuild Jellyfin's sign-in as TV pickers (server cards, "Who's watching?" avatars) with LAN discovery, several users per server, named servers, last-used-wins launch with optional "ask at launch", Account moved to a top-right avatar, and a Matte-style logo.

**Architecture:** `Session` becomes a list of `SavedServer`s, each with its signed-in `User`s, plus `last_server` / `last_user` and two ask flags; old files migrate on load. A new `discovery` module broadcasts Jellyfin's UDP probe. A new `Place::Pick` drives two card screens drawn by a new `ui/pick.slint`; Account leaves the tab row for an avatar button and an `Over::Account` rows panel.

**Tech Stack:** Rust 2021, Slint (software renderer), `matte-sdk` / `matte-http` / `matte-storage`, `serde_json`, `std::net::UdpSocket`.

**Spec:** `docs/superpowers/specs/2026-12-14-sign-in-and-accounts-design.md`

## Global Constraints

- Build and test only through `../.agent/run` (`test`, `check`, `clippy`, `fmt`); never raw `cargo` / `just`. `src/main.rs` is 3.4k lines: grep, then read ranges.
- App colour `#6B4FC8`; gradient = same hue, lightness +0.06 at top, −0.06 at bottom (as `../matte/tools/app-art.py` `shade()`).
- Logo = the two original Jellyfin paths (from `assets/jellyfin.svg`), solid `#FFFFFF`; icon 512×512, glyph 300 px wide; banner 1280×720, glyph ≈271 px wide.
- UI copy in English. Exact strings: "Choose your server", "Found on your network", "Enter an address", "Who's watching?", "Other", "Use your phone", "Switch user", "Switch server", "Ask who's watching at launch", "Ask which server at launch", "Server settings", "Rename", "Remove this server", "Sign out", "Sign in again", "Not answering", "Search again".
- Tokens only in the private store (`session::private_store`), never in logs (`User`'s `Debug` hides it).
- Sessions saved by 0.4.x must load signed in.
- Commit messages: one Conventional Commits line, no body, no `Co-Authored-By`.
- Delivery: release 0.5.0, PRs in order: (1) Task 1, (2) Tasks 2–3, (3) Task 4, (4) Tasks 5–9.

## Review Focus

1. **A 0.4.x session with `others`** (several servers, some signed out) must come back with every server and user, the one in use as `last_server` — Task 3 `migrates_a_session_with_others`.
2. **Same server twice** (typed by address, then found by discovery at another address, or a 0.4.x entry with no id) must merge into one card — Task 3 `adding_a_known_server_merges`.
3. **Removing the server or user in use** must leave a usable session (next server/user, or the pickers), never a dangling `last_*` — Task 3 `removing_the_one_in_use_falls_back`.
4. **A revoked token** (401 on any call) must mark that user "Sign in again", not loop on errors — Task 8 `a_refused_token_asks_to_sign_in_again`.
5. **Discovery garbage** (non-JSON, missing `Address`, a non-http address, our own probe echoed back) must be ignored — Task 4 `ignores_bad_replies`.

---

### Task 1: Matte-style logo

**Files:**
- Modify: `assets/jellyfin.svg`, `assets/jellyfin-tile.svg`, `assets/README.md`
- Create: `assets/jellyfin-rounded.svg`, `tools/art.sh`
- Regenerate: `ui/jellyfin.png` (from `jellyfin-rounded.svg`, 512 px), `jellyfin-tile.png` (1280×720)

- [ ] **Step 1:** Write the three SVGs. Gradient `<linearGradient id="g" x1="0" y1="0" x2="0" y2="1">` from `shade(#6B4FC8,+.06)` to `shade(#6B4FC8,-.06)` (compute with Python's `colorsys`, as `app-art.py`). Outer path `M261.42 23.3C199.83 …Z` and inner path `M261.42 201.62c…Z` copied from today's `assets/jellyfin.svg`, `fill="#fff"`, inside `<g transform="translate(90 93.5) scale(.636)">` (icon) or `translate(490.2 213.4) scale(.574)` (banner). `jellyfin-rounded.svg` = the icon with `rx="110"` on the background rect (in-app logo).
- [ ] **Step 2:** `tools/art.sh`: renders the PNGs with `rsvg-convert` when present, else `magick -background none`; `set -eu`, usage comment like `tools/payload.sh`.
- [ ] **Step 3:** Run `tools/art.sh`; check `file ui/jellyfin.png jellyfin-tile.png` reports 512×512 RGBA and 1280×720.
- [ ] **Step 4:** `assets/README.md`: same CC BY-SA 4.0 credit; changes now read "drawn in white on the app's colour, flat, Matte's app style".
- [ ] **Step 5:** `../.agent/run test` — render tests still pass (logo pixels aren't asserted).
- [ ] **Step 6:** Commit `feat: draw the logo in Matte's app style`.

### Task 2: Server ids, user pictures in the API

**Files:**
- Modify: `src/api.rs` (`Server`, `User`, `PublicUser`, `Api::server`, `Api::sign_in*`, new `Api::avatar`), `src/pictures.rs` (`Pic::Avatar`)
- Test: `src/api.rs` tests module

**Interfaces:**
- Produces: `Server { id: String, url: String, name: String }` (`#[serde(default)] id`); `User { id, name, token, #[serde(default)] image_tag: Option<String> }`; `PublicUser { id: String, name, has_password, primary_image_tag: Option<String> }`; `Api::avatar(&self, user_id: &str, tag: Option<&str>, size: u32) -> Result<Vec<u8>, Error>` (`{url}/Users/{id}/Images/Primary?fillWidth={size}&fillHeight={size}&quality=90{tag}`); `Pic::Avatar` decoded like `Pic::Primary` (square crop).

- [ ] **Step 1: Failing tests** in `api.rs`:
  - `the_server_keeps_its_id`: a fake `/System/Info/Public` answer `{"Id":"<32 hex>","ServerName":"Den"}` gives `Server.id == "<32 hex>"` (use the existing fake-HTTP pattern of `sign_in_with_a_code`).
  - `public_users_have_pictures`: `[{"Name":"Ana","Id":"a1…","PrimaryImageTag":"t1","HasPassword":true}]` → `primary_image_tag == Some("t1")`.
  - `signed_in_users_keep_their_picture_tag`: `AuthenticationResult` with `User.PrimaryImageTag` → `User.image_tag`.
  - `a_user_saved_without_a_picture_loads`: `serde_json` of `{"id":"ab","name":"ana","token":"t"}` → `image_tag == None`.
- [ ] **Step 2:** `../.agent/run test matte-jellyfin api` → FAIL (fields missing).
- [ ] **Step 3:** Add the fields and `avatar()`; `Pic::Avatar` in `pictures.rs` (`download` → `api.avatar`, disk key `avatar-{id}-{tag}`, none when no tag). Fix every `Server { url, name }` / `User { .. }` literal (`demo.rs`, tests) with `..` defaults or the new field.
- [ ] **Step 4:** `../.agent/run test` → PASS.
- [ ] **Step 5:** Commit `feat: keep the server's id and the users' picture tags`.

### Task 3: Several users per server, last used, migration

**Files:**
- Modify: `src/session.rs` (owns the model now), `src/api.rs` (remove `Session`, `Account`), `src/main.rs` (24 uses of `session.server/user/others`), `src/demo.rs`
- Test: `src/session.rs` tests module

**Interfaces:**
- Produces (in `session.rs`):
  - `pub struct Session { pub device_id: String, pub servers: Vec<SavedServer>, pub last_server: Option<String>, pub ask_server: bool, pub ask_user: bool }`
  - `pub struct SavedServer { pub id: String, pub url: String, pub name: String, pub label: Option<String>, pub users: Vec<User>, pub last_user: Option<String> }` with `fn title(&self) -> &str` (label else name) and `fn server(&self) -> Server`.
  - `impl Session`: `load`, `migrate`, `save` (unchanged signatures); `server(&self) -> Option<&SavedServer>`; `user(&self) -> Option<&User>` (the last user of the server in use, only if its token is non-empty); `add_server(&mut self, s: Server)` (merge by id, else by url; updates url and name; becomes `last_server`); `use_server(&mut self, id: &str)`; `signed_in(&mut self, u: User)` (replace by id on the server in use; becomes `last_user`); `use_user(&mut self, id: &str)`; `sign_out(&mut self) -> Option<User>`; `remove_server(&mut self) -> Vec<User>`; `rename(&mut self, label: &str)` (trimmed empty → `None`); `expire(&mut self, user_id: &str)` (token cleared); `launch(&self) -> Launch`.
  - `pub enum Launch { PickServer, PickUser, Ready }`: no server → `PickServer`; `ask_server && servers.len() > 1` → `PickServer`; no `user()` → `PickUser`; `ask_user` and ≥2 users with tokens → `PickUser`; else `Ready`.
- Consumes: Task 2's `Server`, `User`.

- [ ] **Step 1: Failing tests** (replace `servers_keep_their_sign_in`):
  - `migrates_a_session_with_others`: load `{"device_id":"d","server":{"url":"a","name":"A"},"user":{"id":"u1","name":"ana","token":"t"},"others":[{"server":{"url":"b","name":"B"},"user":null}]}` → `servers.len()==2`, `server().unwrap().url=="a"`, `user().unwrap().name=="ana"`, server `b` has no users, ask flags false.
  - `adding_a_known_server_merges`: add `{id:"",url:"a"}`, then `{id:"X",url:"a"}` → one server with id `X`; then `{id:"X",url:"c"}` → still one, url `c`.
  - `several_users_and_the_last_one_wins`: `signed_in(ana)`, `signed_in(leo)` → `user()` is leo; `use_user(ana id)` → ana; `save` then `load` → ana.
  - `removing_the_one_in_use_falls_back`: two servers; `remove_server()` returns its users and `server()` is the other; `sign_out()` on the last user → `user()==None`, `launch()==PickUser`.
  - `launch_asks_only_when_there_is_a_choice`: table over (servers, users, ask flags) → expected `Launch`.
  - `rename_and_reset`: `rename(" Den ")` → title "Den"; `rename("")` → title is the server's name.
  - `an_expired_user_must_sign_in_again`: `expire(id)` → `user()==None`, user still listed.
  - Keep `saved_privately_and_read_back` and `a_session_from_before_local_storage_is_kept`, adapted.
- [ ] **Step 2:** `../.agent/run test matte-jellyfin session` → FAIL.
- [ ] **Step 3:** Implement. Migration: `load` reads a `serde_json::Value`; with a `servers` key it is the new shape, else convert the old one (`server`+`user` first, then each of `others`). Written only in the new shape.
- [ ] **Step 4:** Adapt callers with today's behaviour kept: `api()`, `place()`, `use_server`, `remove_server`, `signed_in`, `sign_out`, `question()`, `setup_rows()` (`Over::Servers` lists `servers`), demo steps. `connected()` calls `add_server`.
- [ ] **Step 5:** `../.agent/run test` and `../.agent/run clippy` → PASS, render tests unchanged.
- [ ] **Step 6:** Commit `feat: keep several users per server and reopen on the last one used`.

### Task 4: LAN discovery

**Files:**
- Create: `src/discovery.rs`
- Modify: `src/main.rs` (`mod discovery;`)

**Interfaces:**
- Produces: `pub struct Found { pub id: String, pub name: String, pub url: String }`; `pub fn parse(reply: &[u8]) -> Option<Found>`; `pub fn search(wait: Duration) -> Vec<Found>` (broadcast to `255.255.255.255:7359`); `pub fn search_at(to: SocketAddr, wait: Duration) -> std::io::Result<Vec<Found>>` (used by `search` and tests). Probe text exactly `Who is JellyfinServer?`. Sends twice (at 0 and `wait/2`), reads until `wait`, dedups by `id`. `search` logs an I/O error (`jellyfin: discovery: …`) and returns empty.

- [ ] **Step 1: Failing tests:**
  - `parses_a_reply`: `{"Address":"http://192.168.1.20:8096","Id":"<32 hex>","Name":"Den","EndpointAddress":null}` → `Found { url: "http://192.168.1.20:8096", name: "Den", .. }`.
  - `ignores_bad_replies`: `b"nope"`, `{"Id":"x"}`, `{"Address":"ftp://a","Id":"<32 hex>","Name":"A"}`, `b"Who is JellyfinServer?"` → all `None`.
  - `finds_a_server_on_loopback`: a thread with a `UdpSocket` on `127.0.0.1:0` answers each probe with the reply above (twice); `search_at(that, 300ms)` → exactly one `Found`.
- [ ] **Step 2:** `../.agent/run test matte-jellyfin discovery` → FAIL.
- [ ] **Step 3:** Implement with `UdpSocket::bind("0.0.0.0:0")`, `set_broadcast(true)`, `set_read_timeout`. A trailing `/` on `Address` is trimmed.
- [ ] **Step 4:** PASS; clippy clean.
- [ ] **Step 5:** Manual check on a Matte box or the x86_64 image (sandboxed): log line shows servers found, or the refusal. Write the result in the PR.
- [ ] **Step 6:** Commit `feat: find Jellyfin servers on the local network`.

### Task 5: Navigation: pickers and the avatar

**Files:**
- Modify: `src/nav.rs`
- Test: `src/nav.rs` tests module

**Interfaces:**
- Produces: `Place::Pick` (cards in one row); `Nav.on_avatar: bool`; `Nav::with(libraries)` now gives `sections = libraries + 1` (Search last); `Nav::account()` removed; `Effect::Account` (OK on the avatar). In `Pick`: Left/Right move `row` within `c.items` (no wrap), OK → `Effect::Open(row)`, Back: with the new `Counts.over: bool` set (a picker opened over something), as `Place::Over` does today (pop, focus back); else as `Place::Setup` (`Step::Exit`).
- From the tab row: Right on the last section → `on_avatar = true`; on the avatar: Left → back to the last section, Down → into the section like Down from a tab, OK → `Effect::Account`, Back → as from a tab.

- [ ] **Step 1: Failing tests:** `pick_is_a_row_of_cards` (Right ×2 over 3 items, a third Right is empty, OK opens 2, Left back to 1); `the_avatar_is_right_of_the_last_tab` (`Nav::with(2)` on section 2 = Search; Right → `on_avatar`; OK → `Effect::Account`; Left → section 2); `the_libraries_come_first_then_search` (replaces the Account one: `search()==2` with 2 libraries). Delete `account_is_one_column`.
- [ ] **Step 2:** `../.agent/run test matte-jellyfin nav` → FAIL.
- [ ] **Step 3:** Implement; remove every Account-section branch (`columns`, Up from the first row, `clamp`).
- [ ] **Step 4:** PASS (main.rs may not compile yet: fix the `account()` callers minimally, Account panel comes in Task 7).
- [ ] **Step 5:** Commit `refactor: navigate card pickers and an avatar right of the tabs`.

### Task 6: The pickers: "Choose your server" and "Who's watching?"

**Files:**
- Create: `ui/pick.slint`, `src/pick.rs` (builds the cards from the state; keeps `main.rs` from growing)
- Modify: `ui/main.slint` (show `Pick` when `place == pick`), `src/main.rs` (`place()`, `Over::Servers` → picker, new `Over::Users`, `setup_open` for cards, discovery start), `src/demo.rs`, `tests/render.rs`

**Interfaces:**
- Consumes: Task 3 `Session` API, Task 4 `discovery::search`, Task 5 `Place::Pick`, Task 2 `Pic::Avatar`.
- Produces: Slint `export struct PickCard { kind: int /* 0 server, 1 user, 2 add, 3 other, 4 phone */, label: string, detail: string, badge: string, has-picture: bool, picture: image, initial: string, color: color }`; `Pick` component props `title`, `subtitle`, `footer`, `cards: [PickCard]`, `focus: int`, `searching: bool`, `error: string`. `pick::server_cards(&Session, &[Found], searching) -> Vec<Card>`; `pick::user_cards(&SavedServer, &[PublicUser], codes: bool) -> Vec<Card>`; `pick::initial_colour(id: &str) -> u32` (fixed palette of 6, Matte app colours: `#1E7A50 #2B6CB0 #8C3A55 #B8432F #2C7484 #6A4BC4`).
- Server cards: saved (title, url, badge "found" when discovered, "Not answering" after a failed connect), then discovered not saved, then "Enter an address" (kind 2). Footer "Search again" when not searching. Avatars 160 px circles, cards 280×200, focus = white ring as `Poster`.
- User cards: signed-in users (badge "Sign in again" when expired), then public users not signed in, then "Other" (kind 3), then "Use your phone" (kind 4) when `codes`. Footer: server title · "change server".
- Flow: no server → servers picker (discovery starts on open, `later()` result, ignored if the picker closed); OK on a saved server → `use_server` → `Launch` decides; OK on a discovered one → `connect(url)`; "Enter an address" → keyboard (`Typing::Server`), errors keep today's `Over::Add` rows ("Try …:8096", "Correct the address"). On a user: signed in → `use_user`; new with password → `Typing::Password`; without → `sign_in(name, "")`; Other → `Typing::User`; phone → `ask_code()`.

- [ ] **Step 1: Failing unit tests** in `pick.rs`: `saved_then_found_then_address` (one saved also discovered → 3 cards: saved with "found", the other discovered, add); `signed_in_users_first_then_public_then_other` (ana signed in, public ana+leo, codes → [ana, leo, Other, Use your phone]); `the_same_user_always_gets_the_same_colour`.
- [ ] **Step 2: Failing render tests** replacing `jellyfin_asks_for_a_server_then_the_address`:
  - `servers_are_cards_and_the_address_is_last`: script `servers-demo` (new demo step: two saved, one found) → focus ring pixel on the first card; `servers-demo right right right ok` → log has `"layout":"address"`.
  - `who_is_watching_shows_avatars`: `users-demo` (Ana with a demo picture, Leo without) → first card's ring is `FOCUS`, centre of Leo's circle is his palette colour.
  Pixel coordinates: read them off the first `tools/screenshots.sh` shot, then pin them.
- [ ] **Step 3:** `../.agent/run test` → FAIL.
- [ ] **Step 4:** Implement `pick.slint`, `pick.rs`, wiring, demo steps `servers-demo` / `users-demo` (no network in headless: discovery returns the demo's found server).
- [ ] **Step 5:** `../.agent/run test`, `clippy` → PASS. `cargo run -- --headless --data /tmp/jf --script "servers-demo shot:/tmp/servers.png"` and `users-demo` — compare with the mockup (direction A).
- [ ] **Step 6:** Commit `feat: pick the server and who's watching from cards`.

### Task 7: Avatar in the header and the Account panel

**Files:**
- Modify: `ui/browse.slint` (remove the Account section `kind == 2` block and the icon on the last two tabs → only Search's; add the avatar at top right), `ui/main.slint`, `ui/screen.slint`, `src/main.rs` (`show_sections`, `rows()`, new `Over::Account`, `Over::ServerSettings`, `Typing::Label`), `tests/render.rs`

**Interfaces:**
- Consumes: Task 5 `Effect::Account`, `Nav.on_avatar`; Task 3 `rename`, `sign_out`, `remove_server`, ask flags.
- Produces: Slint props on the browse screen: `avatar-picture: image`, `avatar-has-picture: bool`, `avatar-initial: string`, `avatar-color: color`, `avatar-name: string`, `avatar-server: string`, `on-avatar: bool`. Avatar 64 px circle at `x = width − margin-x − 64`, `y = 46 − lift`, name and server title right-aligned at its left.
- `Over::Account` rows, in order: header row with the user's picture (`has-picture`) and "name · server title" (kind 2, not focusable is fine as a plain value); "Switch user" → `Over::Users`; "Switch server" → `Over::Servers`; "Ask who's watching at launch" (kind 1, `on = ask_user`, OK toggles and saves); "Ask which server at launch" (kind 1); "Server settings" → `Over::ServerSettings`; "Sign out" → `Question::SignOut`.
- `Over::ServerSettings`: "Rename" (value = title) → keyboard `Typing::Label` pre-filled with the title, "" resets; "Remove this server" → `Question::Remove`.

- [ ] **Step 1: Failing render tests:**
  - `account_is_the_avatar_at_the_top_right`: `library-demo up right right right` (to the avatar) → ring pixel around the avatar; `… ok` → log/screen shows "Switch user".
  - Update `signing_out_is_asked_first…` to the new path: avatar → ok → down×6 to "Sign out".
  - `renaming_a_server`: avatar → Server settings → Rename → log has the keyboard request with the current title as initial text.
- [ ] **Step 2:** `../.agent/run test` → FAIL.
- [ ] **Step 3:** Implement; avatar picture via `Pic::Avatar` (size 64 and 112 for the panel), initial + `pick::initial_colour` otherwise.
- [ ] **Step 4:** PASS; `clippy`.
- [ ] **Step 5:** Commit `feat: move Account to an avatar at the top right`.

### Task 8: Launch, expired tokens, unreachable servers

**Files:**
- Modify: `src/main.rs` (`launched()`, `show_server()`, error handling in `ask()`), `src/demo.rs`, `tests/render.rs`

**Interfaces:**
- Consumes: Task 3 `Session::launch`, `expire`; Task 6 pickers.
- `launched()` / `show_server()`: `Launch::PickServer` → servers picker; `PickUser` → users picker of `server()` (focus on `last_user`); `Ready` → today's library path. After switching user or server, Home's Next up is refreshed as after a sign-in.
- Any answer `Error::Status(401)` (`matte_http::Error`) for the user in use: `session.expire(id)`, save, flash "Sign in again, {name}", show the users picker.
- Connection failure to the server in use at launch: servers picker with that card badged "Not answering" and `error` set from `explain()`.

- [ ] **Step 1: Failing tests:**
  - `a_refused_token_asks_to_sign_in_again` (unit, on a `Jellyfin`-free helper `fn on_refused(session: &mut Session, user_id: &str) -> Launch` in `session.rs` or a demo step `expired-demo`) → `Launch::PickUser`, user badge "Sign in again".
  - Render `launch_asks_who_is_watching_when_set`: demo step `ask-demo` (2 users, `ask_user = true`, relaunch) → users picker on screen.
  - Render `launch_reopens_the_last_user`: two users, last = Leo, `ask_user = false` → library, avatar initial "L".
- [ ] **Step 2:** FAIL. **Step 3:** Implement (401 arrives as `matte_http::Error::Status(401)`; handle it once where `ask()` delivers errors). **Step 4:** PASS.
- [ ] **Step 5:** Commit `feat: reopen where it was left, or ask who's watching`.

### Task 9: Release 0.5.0

**Files:**
- Modify: `Cargo.toml`, `manifest.json`, `CHANGELOG.md`, `README.md`, `matte-repo.toml` (description: "Find your server on the network, sign in with the remote or your phone, one profile per person…"), `docs/screenshots/*` via `tools/screenshots.sh`

- [ ] **Step 1:** Bump to 0.5.0; CHANGELOG entry listing: new logo, server discovery, pickers, several users, named servers, ask at launch, Account avatar.
- [ ] **Step 2:** `tools/version.sh` → OK; `../.agent/run fmt`, `clippy`, `test` → PASS.
- [ ] **Step 3:** Regenerate screenshots (add `servers.png`, `profiles.png`), update README sections on signing in.
- [ ] **Step 4:** Commit `chore(release): v0.5.0`.
