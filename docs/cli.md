# Command-line usage

Build with `cargo build -p system35-cli`. It produces two executables with
the same commands. `system35` is the console tool used in this guide.
`System35-rs` is the player: on Windows it opens no console window when
double-clicked.

## Inspect archives

```text
system35 ald list <game>GA.ALD <game>GB.ALD
system35 ald extract <game>SA.ALD <out-dir> --name ｽﾀｰﾄ.SCO
system35 ald extract <game>SA.ALD <out-dir> --link 0
```

Supply all referenced volumes of one set. The last filename letter selects
the volume slot (A=1, B=2). Footer disagreements are reported explicitly.
Extraction checks selected paths before writing and never overwrites files.
Names are matched after strict Shift_JIS decoding. Ambiguous names require
`--link` with the zero-based index printed by `list`.

See [ALD format notes](formats/ald.md) and the
[Kichikuou regression inventory](games/kichikuou-rance.md). To run the
local game-data regression, set `SYSTEM35_SAMPLES` to the sample root.
Without it, the test prints a skip message. Only counts and hashes are stored
in the repository.

## Inspect scenarios

```text
system35 sco disasm <game>SA.ALD --name SET.SCO
system35 sco disasm <game>SA.ALD --link 0
system35 sco text <game>SA.ALD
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
See [SCO evidence and opcode coverage](formats/sco.md) for supported
headers, original-runtime addresses, code/data boundaries and text comparison.

## Run scenarios

```text
system35 run <game> --input <input-file>
system35 run <game> --input <input-file> --choices 5 --seed 1
system35 run <game> --input <input-file> --max-lines 200 --trace
```

The game path is a folder holding the scenario ALD volumes, a folder with
such a `GAMEDATA` folder, or a CUE sheet whose data track holds the game
(see [starting without arguments](#play-in-a-window)). Execution starts at
the native first link and its SCO header entry. The CLI prints visible
message buffers. A line may include literal text, formatted numbers and
stored strings. Offscreen draws stay out of stdout.

At a menu, numbered labels appear and `choice>` prompts on stderr. Enter
a one-based number or `cancel` on stdin. Invalid entries re-prompt.
EOF exits with code 4 at the pending menu. `--choices 1,2,1` supplies
answers without stdin; when they run out, execution stops at the next menu.
Answer exhaustion exits with code 3. Halt and a requested line limit exit
with code 0. Execution errors use code 1. `--choices cancel` supplies the
native cancel result: clear the menu and continue after `]`.

| Option | Meaning |
|---|---|
| `--choices N,...` | Comma-separated positive option numbers or `cancel`. |
| `--max-lines N` | Stop after N messages; option labels do not count. Zero executes nothing. |
| `--trace` | Write instruction locations, raw message/option bytes, offscreen draws and audio events to stderr. |
| `--music PATH` | Override automatic music discovery with a CUE sheet or numbered-track directory. |
| `--seed N` | Unsigned 32-bit native RNG starting state. Default 1; zero is preserved. |
| `--clock-baseline N` | Unsigned 32-bit virtual tick baseline. Default 0. |
| `--step-limit N` | Positive instruction limit since the last visible message or choice. Default 1,000,000. |
| `--encoding NAME` | Display code page, default Shift_JIS. Raw bytes are retained independently. |

Coverage is printed on stderr even when execution fails. It includes
instructions, distinct commands, messages, offscreen draws, choices, seed
and clock baseline. Each stubbed or unimplemented command also has counts.
The trace uses zero-based ALD link IDs and hexadecimal SCO byte offsets.
Unknown commands fail with their name and location.

## Current scope

The [Kichikuou input fixture](../crates/system35-cli/tests/data/kichikuou-input.txt)
supplies title/map pointer states and the recorded graphics/CPU benchmark
answers. Pass its path with `--input`. Other pointer screens need their
own entries. Save slots persist in memory for one run; queries are empty
until QD creates a slot. The CLI does not write game files.

Desktop answers default to 640×480×32 on every platform. Use
`--desktop W,H,BPP` to reproduce a recorded comparison environment.

See [VM semantics and substitutions](formats/vm.md) and the
[tested game paths](games/kichikuou-rance.md). `run` itself draws nothing; see
[play in a window](#play-in-a-window). A full playthrough remains incomplete.

## Render indexed frames

```text
system35 render <game> --at title --out title.png
system35 render <game> --input <input-file> --at message:1 --out message.png
system35 render <game> --input <input-file> --at choice:1 --highlight 5 --out menu.png
system35 render <game> --input <input-file> --choices 5 --at pc:13:0x145:2 --out map.png
```

The data directory must contain the complete G and S ALD sets. The renderer
executes the same VM as `run` and writes an indexed PNG with 256 palette
entries. It creates no window, writes no game files and refuses an existing
output. PNG generation requires a `.png` output filename, in any case.
The output file is created before the VM runs, so an unusable path fails at
once; a render that stops with an error removes it again.

`title` stops at the first pointer query after the scenario has drawn its
input screen. `message:N` stops after the Nth visible message buffer is
drawn. `choice:N` stops after the Nth menu is drawn. Counts are positive;
offscreen text does not count as a visible message. `--highlight N` draws
the two native outlines around a one-based option of the `choice:N` menu.
It applies to no other menu and requires a `choice:N` checkpoint.

`pc:P:0xOFFSET[:VISIT]` stops before an instruction at a zero-based page and
hexadecimal offset. VISIT defaults to one. The extra event used to flush a
message does not count as another PC visit. Pending menu restoration is
completed before the checkpoint. The map example above stops before the
second menu opens, after choosing the end-turn option at the first menu.

`--input`, `--choices`, `--seed`, `--clock-baseline` and `--step-limit` have
the same meaning as in `run`. A render that needs another menu answer,
halts, reaches an unsupported effect or exceeds its limit before the
checkpoint fails. It does not write a partial frame for those errors.

Text uses Windows GDI and defaults to **MS PGothic**. `--font <face>`
selects another installed Japanese face with the native LOGFONT fields.
A missing face or unexpected substitution fails clearly. No font is
bundled. Non-Windows rasterization is incomplete. Native font parameters,
the observed default-font mapping and remaining graphics limits are in
[the format notes](formats/graphics.md).

## Pointer and desktop input

`run --desktop W,H,BPP` overrides the portable 640×480×32 desktop answer.
`run --input <file>` reads a UTF-8 pointer map. Each line is
`page:0xoffset x,y,buttons`, with a zero-based page and a hexadecimal
offset that must start with `0x`. A leading UTF-8 byte order mark, CRLF
line ends, empty lines and `#` comments are accepted. Entries are reused on
each visit; duplicate addresses and repeated `--input` or `--desktop` options
are rejected. Buttons use 16 for left and 32 for right.
An IM without a matching entry reports a missing host capability and names
the line to add.
A line `page:0xoffset timer=N` supplies a measured timer result at that
ZT instruction. Other timer reads use the virtual clock. The supplied
game fixture uses 1/1, as measured by the original on modern hardware.
These answers live in the input file because they belong to one game's
scenario addresses. Without them, those reads use the virtual clock, and
branches that depend on the benchmark result can differ from the original.

## Play in a window

```text
system35 play <game>
system35 play <game> --font "MS PGothic" --seed 1
system35 play <game> --runtime <SYSTEM35.EXE>
```

`play` requires Windows and the complete G and S ALD sets; W volumes supply
effects. It presents the
viewport in a resizable window, initially at 1:1 size. Resizing uses the
original's nearest-color stretch independently in each direction.
The title screen accepts mouse clicks. On the strategy map, right-click
opens the menu, left-click selects an option after release, and right-click
cancels. The menu outline follows the pointer. The original's keyboard
bits and menu behavior are documented in [desktop input](formats/desktop.md).

The desktop host uses real `GetTickCount` time for timers, fades, reveals
and waits. Its default seed and clock origin come from that clock.
`--seed` and `--clock-baseline` override the initial values. `--input` can
override individual pointer or benchmark answers using the same format
as `run`; other input comes from the window. `--step-limit` still guards
silent execution, while live input polls allow the player to wait.
`run` and `render` retain their virtual clock and input-file behavior.

The default font is MS PGothic, with the same strict installed-face check
as `render`. A's built-in 16×16 wait marker is read from the player's
matching Japanese `SYSTEM35.EXE`. `--runtime` selects this file explicitly;
otherwise the data directory and its parent are checked for that name.
Its full build hash is verified. The file is read as data. No copy of the
marker or a font is bundled. An A command without that resource fails
clearly. Other custom bitmap characters remain incomplete.

For a displayed checkpoint, combine `--at` with `--out`:

```text
system35 play <game> --at message:1 --out message.png
```

The checkpoint syntax matches `render`. The PNG contains the logical
displayed viewport, including the current menu highlight. The window
keeps displaying it until closed. Output paths follow `render`'s existing
file and failure-cleanup rules. `--trace` prints numeric input, drawing
and checkpoint boundaries and audio events to stderr. `render --trace` also
reports its silent audio state.

Music is found automatically in the game folder and up to three parent
folders. Supported layouts are a BINARY CUE plus `.img`/`.bin`, or a folder
of numbered WAV, FLAC, Ogg Vorbis or MP3 tracks. `Track02.wav` means physical
CD track 2. `--music <cue-or-directory>` overrides discovery. Missing or
unusable music never stops the game: effects stay available and a notice
names what was skipped. See [audio sources and commands](formats/audio.md)
for search order, numbering and limits.

With no arguments, the executable searches the current folder, then the
folder beside the executable. Each may hold the game files directly, a
`GAMEDATA` folder, or a CUE whose data track holds the game. A complete
loose layout takes priority over a disc.

For the official disc-image layout, put `System35-rs.exe` beside the CUE
and image, then double-click it:

```text
Game/
  DISC.cue
  DISC.img
  System35-rs.exe
```

The engine reads game files and the original wait-marker resource directly
from the image, and uses the same CUE for music. No files need to be copied
out, and no drive needs to be mounted. The existing loose `GAMEDATA` layout
still works. `run`, `render` and `play` also accept a CUE path in place of
the game-data directory.

An official update file overrides the game's copy of the same file. The
nearest copy wins: a file beside the CUE, then one in
`GAMEDATA`, then the disc. The same applies to a complete `GAMEDATA`
folder: an update beside it replaces its file. Modification
times do not decide which file wins. Complete names are matched, including
the documented legacy-extractor spelling; unrelated prefixes are not
merged. See [disc names, limits and overrides](formats/iso9660.md).

`System35-rs.exe` uses the Windows GUI subsystem, so starting it from
Explorer creates no console window. Errors without a terminal appear in a
message box with the same diagnostic text. Run from a terminal, it attaches
to that console and preserves redirected output, but shells do not wait for
a GUI program or report its exit code; use `system35` for scripts. Its name
also keeps it apart from an original `SYSTEM35.EXE` beside loose files.

The desktop dependency is optional. A headless CLI build uses
`cargo build -p system35-cli --no-default-features`; it has no dependency
on `system35-desktop`. `run` and `render` never create audio output.

### Saves, settings and application menus

Game save/load screens use the original scenario commands. A loose layout
writes `<prefix>S[A..Z].ASD` beside the ALDs. A disc layout creates
`savedata` beside the CUE and writes the same filenames inside it. Copy
these ASD files between that directory and the original game's save
directory to carry progress between players. `--save-dir <directory>`
optionally selects another writable location. An unwritable location
returns v0=255 to the scenario and keeps playing. Each kind of failure
(saves, settings, fonts) prints one notice per session.
`System35-rs.exe` started without a console, for example by a double-click,
writes its notices to `system35.log` in the same directory instead. Each run
replaces the log, and a run without notices leaves none.

Settings are UTF-8 `system35.settings` in the same writable directory.
The file records font, window/fullscreen mode, fullscreen size and automatic
cursor movement. No registry values are read or written. No image or ALD
is modified. See [the native fields and ASD layout](formats/asd.md).

The menu bar and icon come from the same validated runtime as the wait
marker. It offers native window modes and scales, font selection, automatic
cursor speeds, skip until the next choice, image export, version and quit.
Fullscreen uses owned windows and leaves the display mode unchanged.
Its menu appears at the top edge; deactivation returns to windowed mode.
Closing its black background, such as with Alt+F4, asks the quit question;
the original runtime closes the game without asking.
Image export writes the logical indexed DIB to `ALCG0000.BMP` and onward
in the writable directory. Closing, menu Exit and scenario ZZ0 ask the
native confirmation question. Two cancelled quits reveal the staff dialog.
Debug menus remain hidden during a normal start.
