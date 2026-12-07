<h1 align="center">System35-rs</h1>

<p align="center">
  <a href="https://github.com/Plastic-time/System35-rs/actions/workflows/ci.yml"><img src="https://github.com/Plastic-time/System35-rs/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="#license"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue" alt="License: MIT OR Apache-2.0"></a>
  <img src="https://img.shields.io/badge/rust-1.90%2B-orange" alt="Rust 1.90+">
</p>

<p align="center">English | <a href="README.zh-CN.md">简体中文</a></p>

**System35-rs** is a Rust reimplementation of AliceSoft's System 3.5 visual
novel engine, starting with 鬼畜王ランス (Kichikuou Rance, 1996). It reads the
game's original archives and compiled scenarios, runs them on its own virtual
machine, and handles the drawing, sound and saves itself.

<table>
  <tr>
    <td align="center" width="50%"><img src="docs/images/title.webp" alt="鬼畜王ランス title screen running in System35-rs" width="100%"><br><sub>Title screen</sub></td>
    <td align="center" width="50%"><img src="docs/images/scene.webp" alt="鬼畜王ランス opening scene running in System35-rs" width="100%"><br><sub>Opening scene</sub></td>
  </tr>
</table>

<p align="center"><sub>鬼畜王ランス running in System35-rs. All artwork belongs to its respective owners.</sub></p>

This repository contains only the engine and ships no game data. To use it, you
need your own copy of the game.

> [!NOTE]
> System35-rs is not finished. 鬼畜王ランス starts straight from its disc image,
> plays its effects and CD music, reaches the strategy map and saves in the
> original format. Some commands used later in the story are not implemented
> yet, so it can't be played to the end. It is ready if you want to unpack
> archives, read scenarios, follow along or help out.

## What works

| Area | Status | Notes |
|---|---|---|
| ALD archives | Works | Listing and extraction, including split volumes |
| SCO scenarios | Works | Disassembly; all 201 pages re-encode byte for byte |
| Disc images | Works | Reads game files straight from `DISC.cue` and `DISC.img`, with no mounted drive |
| Text mode | Works | Plays the story in a terminal; type a number to make a choice |
| Window | Preview | Windows only. Resizable, windowed or fullscreen, with mouse input |
| Graphics | Partial | PMS images, palette fades, reveals, waits and native GDI text. A few drawing commands (CL, CM, CP, CD and some effect variants) are not done yet |
| Sound | Preview | WAV effects, CD music from the disc image or ripped WAV/FLAC/Ogg/MP3 tracks, software mixing |
| Saves | Works | The original ASD format. Save files can be copied to and from the original game |
| Menus, settings | Works | The original menu bar and dialogs. Settings are a text file; the registry is not used |
| Full playthrough | Not yet | See [Tested games](#tested-games) |
| Other platforms | Not yet | Only the window and sound output are tied to Windows. Archives, scenarios, text mode and headless rendering don't depend on it |

## Tested games

| Game | Build | Title | Opening | First turn on the map |
|---|---|:---:|:---:|:---:|
| 鬼畜王ランス (1996) | Japanese disc | yes | yes | yes |
| 鬼畜王ランス (1996) | Japanese disc with its bundled update | yes | yes | yes |

Twelve stable frames from the two builds have been compared with the original
engine: the title, the first three lines of dialogue, the first menu and the
map after the first turn. All twelve match pixel for pixel. A headless run that
ends every turn reaches the fourth week of May, then stops at the `MP`
command, which is not implemented yet. No one has played the game to the end
on this engine. The game is for adults only. The files and hashes of the
tested builds are listed in [`docs/games/`](docs/games/kichikuou-rance.md).

## Quick start

You'll need Rust 1.90 or newer.

```sh
git clone https://github.com/Plastic-time/System35-rs
cd System35-rs
cargo build --release
```

To play on Windows, copy `target/release/System35-rs.exe` into the folder that
holds the official download's `DISC.cue` and `DISC.img`, then double-click it.
It opens no console window. Saves and settings go to `savedata` in the same
folder. Without a console, notices go to `system35.log` there.

From a terminal, `game-dir` below is that folder, a folder with `GAMEDATA`,
or the CUE sheet itself. The terminal and headless commands take their
pointer and benchmark answers from an input file; the one for 鬼畜王ランス is
in the repository.

```sh
# play in a window (Windows)
cargo run --release --bin system35 -- play "game-dir"

# read the story in a terminal
cargo run --release --bin system35 -- run "game-dir" --input crates/system35-cli/tests/data/kichikuou-input.txt

# render one frame without a window
cargo run --release --bin system35 -- render "game-dir" --input crates/system35-cli/tests/data/kichikuou-input.txt --at title --out title.png

# look inside extracted archives and scenarios
cargo run --release --bin system35 -- ald list "GAMEDATA/鬼畜王GA.ALD" "GAMEDATA/鬼畜王GB.ALD"
cargo run --release --bin system35 -- sco disasm "GAMEDATA/鬼畜王SA.ALD" --link 0
```

See [docs/cli.md](docs/cli.md) for every command.

## Layout

| Crate | Role |
|---|---|
| `system35-core` | ALD archives, SCO scenarios, PMS images, ASD saves and the virtual machine. Standard library only, no `unsafe` |
| `system35-host` | Software drawing, GDI text, PNG, music sources and software audio mixing |
| `system35-desktop` | Windows windowing, menus, input and waveOut output |
| `system35-cli` | The `system35` command, and `System35-rs`, the same program without a console window for players |

The desktop dependency is optional; headless builds use `--no-default-features`.

The formats and the engine's behavior are documented in detail:
[ALD](docs/formats/ald.md), [SCO](docs/formats/sco.md), the
[virtual machine](docs/formats/vm.md), [images](docs/formats/images.md),
[graphics](docs/formats/graphics.md), [audio](docs/formats/audio.md),
[saves and settings](docs/formats/asd.md), [desktop input](docs/formats/desktop.md),
[disc images](docs/formats/iso9660.md) and [time](docs/formats/time.md). Every
claim is marked as observed, derived or inferred.

## Roadmap

- [x] M0 archives
- [x] M1 scenarios
- [x] M2 text virtual machine
- [x] M3 graphics and window
- [x] M4 sound
- [x] M5 saves, menus, settings
- [ ] **M6 a full playthrough** of 鬼畜王ランス, recorded in `docs/games/`

## Contributing

What helps most is hearing how other games do. If you own a System 3.5 game,
try it and [open an issue](https://github.com/Plastic-time/System35-rs/issues/new/choose)
to tell us how far it gets. Screenshots are welcome as long as they aren't
explicit. Please don't upload game files or post download links. If you'd like
to work on the code, see [CONTRIBUTING.md](CONTRIBUTING.md).

If you find this project useful, a star helps others discover it.

## Disclaimer

This is an unofficial project and is not affiliated with AliceSoft or any game
company. System 3.5 and all game titles belong to their respective owners.

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or
[MIT](LICENSE-MIT) at your option.

The executable includes
[Symphonia](https://github.com/pdeljanov/Symphonia) for FLAC, Ogg Vorbis and
MP3 music, which is licensed under the Mozilla Public License 2.0.
