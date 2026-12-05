# Command-line usage

Build with `cargo build -p system35-cli`. The executable is `system35`.
Archive inspection and extraction examples are in the [README](../README.md).

## Run scenarios

```text
system35 run <game-data-dir>
system35 run <game-data-dir> --choices 5 --seed 1
system35 run <game-data-dir> --max-lines 200 --trace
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

The Kichikuou Rance text host starts a fresh game and opens the scenario's
map menu. These pointer substitutions are pinned to the supported SCO
identities. They do not implement arbitrary graphical menus or map clicks.
Other pointer screens fail explicitly. Save queries use absent-file
results; saves are acknowledged without persistence. The game data is
read-only to this CLI.

Windows desktop metrics are queried through PowerShell and Win32 APIs for
ZZ3. Other platforms can use the core with their own host, but the CLI has
no non-Windows desktop query yet. Synthetic tests do not require it.

See [VM semantics and substitutions](formats/vm.md) and the
[tested game paths](games/kichikuou-rance.md). Rendering, audio, complete
menus, persistent saves and a full playthrough are incomplete.
# Pointer and desktop input

`run --desktop W,H,BPP` overrides the portable 640×480×32 desktop answer.
`run --input <file>` reads a UTF-8 pointer map. Each line is
`page:0xoffset x,y,buttons`, with a zero-based page and hexadecimal offset.
Empty lines and `#` comments are ignored. Entries are reused on each visit;
duplicate addresses are rejected. Buttons use 16 for left and 32 for right.
An IM without a matching entry reports a missing host capability.

