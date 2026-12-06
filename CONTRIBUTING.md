# Contributing

Thanks for helping. Issues and pull requests are welcome.

## Build and test

You need Rust (stable, at least the `rust-version` in `Cargo.toml`). The TV
OS SDK is fetched from the TV OS repository at the commit `Cargo.toml` pins.

```sh
cargo test                                       # unit tests and headless renders
cargo clippy --all-targets -- -D warnings
cargo fmt
```

The app runs without TV OS, headless, against a made-up server
(`src/demo.rs`): that is how the tests and the screenshots are made. It
never talks to a real server headless.

```sh
cargo run -- --headless --data /tmp/jf --script "library-demo right shot:/tmp/films.png"
tools/screenshots.sh                             # regenerate docs/screenshots/
```

To run it inside TV OS on a PC, see *Run it on a PC* in the README.

## Pull requests

- Commit messages follow [Conventional Commits](https://www.conventionalcommits.org/)
  (`feat(search): …`, `fix: …`).
- Add a line to `CHANGELOG.md` under *Unreleased*.
- Regenerate the screenshots if a screen changed.

## Releasing

1. Move *Unreleased* in `CHANGELOG.md` to a new version section.
2. Set the same version in `Cargo.toml` and `app.toml` (`tools/version.sh`
   checks they agree), commit `chore(release): vX.Y.Z`.
3. Tag `vX.Y.Z` and push the tag: the *Release* workflow builds the package
   and publishes it with its SHA-256.
4. In TV OS, update the app's entry in `policy/catalog.toml` (version, URL,
   SHA-256, size) so the Catalogue offers it.

## Updating the TV OS SDK

`tvos-app`, `tvos-http` and `tvos-app-build` are pinned to one TV OS commit.
Bump all three `rev`s together, and keep `slint` at the version that commit
uses.
