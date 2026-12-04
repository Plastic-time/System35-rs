# system35-rs

<p><a href="README.md">English</a> | <a href="README.zh-CN.md">简体中文</a></p>

A Rust reimplementation of AliceSoft's System 3.5 visual novel engine, starting
with 鬼畜王ランス (Kichikuou Rance, 1996).

**Status:** early. Nothing runs a game yet. See [Milestones](#milestones).

system35-rs contains engine code only. It ships no game data. To play, point it
at a copy of the game you own.

## Layout

| Crate | Role |
|---|---|
| `system35-core` | ALD archives, SCO scenarios, System39.ain, VM. Standard library only. |
| `system35-cli` | `system35` command: inspect, unpack, disassemble, trace. |

Host crates for windows, rendering and audio arrive with milestone M3.

## Milestones

1. **M0 archives**: read ALD link tables and entries.
2. **M1 scenarios**: decode SCO pages and System39.ain, disassemble.
3. **M2 text VM**: run a scenario in the terminal, print lines, take choices.
4. **M3 graphics**: PMS/QNT/VSP images, sprites, text window, fonts.
5. **M4 audio**: WAV effects, music tracks, MIDI.
6. **M5 saves, menus, settings.**
7. **M6 a full playthrough** of a tested title, recorded in `docs/games/`.

## Documentation

- [`docs/formats/`](docs/formats/): file formats. Each claim is marked as
  observed, derived, or inferred.
- [`docs/games/`](docs/games/): tested titles, file hashes, results.

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or
[MIT](LICENSE-MIT) at your option.
