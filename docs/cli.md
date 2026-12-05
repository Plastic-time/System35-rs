# Command-line usage

Build with `cargo build -p system35-cli`. The executable is `system35`.
Archive inspection and extraction examples are in the [README](../README.md).

## Run scenarios

```text
system35 run <game-data-dir> --input <input-file>
system35 run <game-data-dir> --input <input-file> --choices 5 --seed 1
system35 run <game-data-dir> --input <input-file> --max-lines 200 --trace
```

The directory must contain the scenario ALD volumes. Execution starts at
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
| `--trace` | Write instruction locations, raw message/option bytes and offscreen draws to stderr. |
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
[tested game paths](games/kichikuou-rance.md). Rendering, audio, complete
menus, persistent saves and a full playthrough are incomplete.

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
