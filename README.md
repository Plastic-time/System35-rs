# System35-rs

<p><a href="README.md">English</a> | <a href="README.zh-CN.md">简体中文</a></p>

A Rust reimplementation of AliceSoft's System 3.5 visual novel engine, starting
with 鬼畜王ランス (Kichikuou Rance, 1996).

**Status:** not finished. Milestones M0 to M5 are done. M6, a complete
playthrough, has not started. See [Milestones](#milestones).

### What works

- On Windows, put `System35-rs.exe` beside the official download's
  `DISC.cue` and `DISC.img` and double-click it. Game files are read directly
  from the image. No console window, mounted drive or other program is needed.
  Existing `GAMEDATA` layouts also work; see
  [starting without arguments](docs/cli.md).
- A resizable window with mouse input, timed palette fades, reveals and waits.
- WAV effects, and CD music from the player's own disc image or ripped tracks.
- The original menu bar, dialogs and settings.
- Saves in the original ASD format, which can be copied to and from the
  original game. Disc games save in `savedata` beside the CUE; loose games
  save beside their ALDs. Settings are a text file there; the registry is not
  used. Without a console, notices go to `system35.log` in the same place.
  See [saves and settings](docs/formats/asd.md).
- The CLI lists and extracts ALD sets, disassembles SCO pages, runs scenarios
  in the terminal and renders indexed PNG frames with native GDI text.

### What has been checked

- Both Japanese scenario sets reach the first menu and one later turn.
- Twelve stable opening, menu and map frames match the original pixel for
  pixel.

### Not done yet

- A complete playthrough. Later scenes, endings and CG have not been compared
  with the original.
- Only 鬼畜王ランス (Japanese) has been tested.
- The window and sound host is Windows only. Other systems build the
  headless tools.

System35-rs contains engine code only. It ships no game data. To play, point it
at a copy of the game you own.

## Layout

| Crate | Role |
|---|---|
| `system35-core` | ALD archives, SCO scenarios, PMS decoding and VM. Standard library only. |
| `system35-host` | Software drawing, GDI text, PNG, music sources and software audio mixing. |
| `system35-desktop` | Windows presentation, local input and waveOut output. |
| `system35-cli` | `system35` command: inspect, unpack, disassemble, trace, render, play. `System35-rs` is the same program without a console window, for players. |

The desktop dependency is optional; headless builds use `--no-default-features`.

## Milestones

1. **M0 archives (done)**: ALD link tables, volumes and extraction.
2. **M1 scenarios (done)**: decode SCO pages, disassemble and re-encode.
3. **M2 text VM (done)**: run a scenario in the terminal, print lines, take choices.
4. **M3 graphics (done)**: indexed rendering, fonts, Windows input and timed drawing.
5. **M4 audio (done)**: PCM effects, CD tracks, ripped music and software mixing.
6. **M5 saves, menus, settings (done)**: compatible ASD files, native menus and file-based settings.
7. **M6 a full playthrough** of a tested title, recorded in `docs/games/`.

## Documentation

- [`docs/formats/`](docs/formats/): file formats. Each claim is marked as
  observed, derived, or inferred.
- [`docs/games/`](docs/games/): tested titles, file hashes, results.
- [CLI usage](docs/cli.md): running scenarios, choices, traces and limits.

## Inspect an archive set

```text
cargo run -p system35-cli -- ald list <game>GA.ALD <game>GB.ALD
cargo run -p system35-cli -- ald extract <game>SA.ALD <out-dir> --name ｽﾀｰﾄ.SCO
cargo run -p system35-cli -- ald extract <game>SA.ALD <out-dir> --link 0
```

Supply all referenced volumes of one set. The last filename letter selects
the volume slot (A=1, B=2). Footer disagreements are reported explicitly.
Extraction checks selected paths before writing and never overwrites files.
Names are matched after strict Shift_JIS decoding. Ambiguous names require
`--link` with the zero-based index printed by `list`.

See [ALD format notes](docs/formats/ald.md) and the
[Kichikuou regression inventory](docs/games/kichikuou-rance.md). To run the
local game-data regression, set `SYSTEM35_SAMPLES` to the sample root.
Without it, the test prints a skip message. Only counts and hashes are stored
in the repository.

## Inspect scenarios

```text
cargo run -p system35-cli -- sco disasm <game>SA.ALD --name SET.SCO
cargo run -p system35-cli -- sco disasm <game>SA.ALD --link 0
cargo run -p system35-cli -- sco text <game>SA.ALD
```

Disassembly shows offsets, opcodes, decoded operands and raw bytes. Text
output includes the page ID, offset, text/choice kind, quoted text and raw
hex. Both commands accept all volumes of one scenario set. `--encoding`
selects the display code page for text and source-name display; the default
is Shift_JIS. `--name` matches the exact, strictly decoded Shift_JIS ALD
entry name. Variable operands include R/V form, width, high bit and suffix.
Closing the output pipe exits quietly with success. Raw bytes remain
available independently of decoding. Static text does not evaluate dynamic
H/X insertions or execute choices.

Both Japanese scenario sets re-encode byte-identically on all 201 pages.
See [SCO evidence and opcode coverage](docs/formats/sco.md) for supported
headers, original-runtime addresses, code/data boundaries and text comparison.

## Run a scenario

To open the graphical host on Windows:

```text
cargo run -p system35-cli -- play <game>
```

Supply the complete G and S ALD sets. The font defaults to MS PGothic;
`--font` selects another installed face. Right-click the strategy map to
open its menu, then left-click an option. A's wait marker uses the matching
original `SYSTEM35.EXE`, found beside the data or selected with `--runtime`.
Play validates the runtime before opening its window. Use `--runtime` if
no matching build is found automatically.
See [window and timing options](docs/cli.md#play-in-a-window).

To print scenario text in the terminal:

```text
cargo run -p system35-cli -- run <game> --input <input-file>
cargo run -p system35-cli -- run <game> --input <input-file> --choices 5 --seed 1 --trace
cargo run -p system35-cli -- run <game> --input <input-file> --max-lines 200
```

The data directory must contain the scenario ALD volumes. Execution starts
at the native entry and prints visible message buffers in execution order.
Offscreen font initialization appears only in `--trace`. Choices print
numbered labels and read stdin. `--choices` supplies answers; exhaustion
stops at the next choice. `--max-lines` limits messages and excludes option
labels. Trace and coverage go to stderr. The code page defaults to Shift_JIS
and can be selected with `--encoding`.
Pointer and benchmark answers come from `--input`; desktop metrics are
portable defaults or caller-supplied values. Saves stay in memory for the
current run. See [CLI usage](docs/cli.md) for the game input fixture.
See [the VM subset and host substitutions](docs/formats/vm.md) for current
limits, error reporting and `--step-limit`.

## Render a frame

```text
cargo run -p system35-cli -- render <game> --at title --out title.png
cargo run -p system35-cli -- render <game> --input <input-file> --at message:1 --out message.png
```

Supply the complete graphics and scenario ALD sets. `--font` overrides
MS PGothic; a missing Japanese font is reported explicitly. The renderer
keeps palette indices and performs no real-time playback. See
[CLI usage](docs/cli.md#render-indexed-frames) and
[graphics semantics](docs/formats/graphics.md).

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
