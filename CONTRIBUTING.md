# Contributing

Thanks for your interest in System35-rs! Bug reports, game reports and pull
requests are all welcome.

## Build and test

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

You don't need a game to run these, because the test fixtures are generated in
code. The real-game regression tests read local copies of the games and are
skipped unless `SYSTEM35_SAMPLES` is set.

## What doesn't belong here

Please don't add game files, extracted assets, decoded scenarios or download
links to the repository, issues or pull requests. Screenshots of System35-rs
running a game are fine as long as they aren't explicit.

## Pull requests

- Keep each pull request to one change, and include a test that fails without it.
- `system35-core` uses only the standard library, contains no `unsafe` code and
  returns an error on malformed input. Please keep it that way.
- Engine behavior can differ between runtime builds and game releases, so say
  which ones you checked. In `docs/formats/`, mark each claim as observed,
  derived or inferred.
- Commit subjects follow Conventional Commits, for example `fix(vm): ...`.

## Where to help

- Reports on System 3.5 games that aren't in `docs/games/`.
- Commands that `system35 run` reports as unimplemented or stubbed. The list is
  printed when the program exits; their semantics are in
  [`docs/formats/vm.md`](docs/formats/vm.md).
- Support for other platforms once the graphical host arrives.
