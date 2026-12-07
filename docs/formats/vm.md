# S350 execution

Native addresses below refer only to the Japanese System3.5 1.00 runtime,
SHA-256 `ac99fbcd47ae1ad1f8a6d16f55e76d8ca903ecc20f6172ddb7058b3822b01811`.
The text interpreter reaches the first scenario menu and one subsequent
turn in both Japanese scenario sets. Full execution remains **incomplete**.

## Design

- **Observed value model:** CALI uses unsigned 16-bit words. Addition and
  multiplication saturate at 65535, subtraction saturates at zero, and
  division by zero returns zero (`0x41F159`). `Expression::evaluate` shares
  these operations with constant folding. Variable reads use the VM bank.
- **Observed storage:** the scalar bank at `0x4318B8` contains 8192 words.
  `0x423C75` resolves references through eight-byte descriptors at
  `0x439334`. `DC` allocates a slot of N+2 zeroed words (`0x423940`);
  `DS` binds a scalar base index, constant offset and array slot. Normal
  access permits indices through N. An excessive index diagnoses and uses
  scalar zero; an absent array diagnoses and uses the original scalar.
  These fallback addresses are preserved. Diagnostic UI is not implemented.
- **Observed strings:** the default configuration is 5000 slots of 50 bytes
  (`0x436570/0x436574`). `MS` writes a colon-terminated byte string
  (`0x41DB25`); `MM` copies source slot to destination (`0x41D4F1`). Slot
  indices are one-based. The current implementation requires room for NUL
  and rejects overruns; native unchecked memory access is not emulated.
- **Derived host boundary:** `system35-core::vm::Host` receives evaluated
  platform command arguments and supplies ticks, clock advancement and
  random results, desktop metrics and input states. The core uses only the
  standard library. The CLI loads scenario ALD links with `ExecutablePage`.
  Instruction and CALI parsing reuse the static decoder's readers in `sco`.
  Dynamic G2+, EE/EG, O and SV shapes use the VM's variable lookup.
- **Derived event boundary:** the core returns buffered message, draw and
  choice events with their page and offset. The CLI expands compact kana and
  decodes the caller's code page, default Shift_JIS. Source bytes are never
  interpreted as UTF-8 by the VM.
- **Observed choice design:** `$` uses global open/closed state at
  `0x438394`, including across page calls (`0x421F52`). Opening records a
  target; closing commits accumulated text. `]` selects and jumps
  (`0x422006`). The text-host design exposes a choice event to the CLI,
  which reads a one-based number or `--choices`. Empty labels are valid;
  an empty menu continues. The native table fits 15 targets. Selection
  clears the list and jumps in the current page. Interactive invalid entries
  re-prompt. EOF exits with code 4; scripted answer exhaustion exits with
  code 3. Halt and the requested line limit exit with code 0.
- **Derived hang guard:** `--step-limit N` defaults to 1,000,000 steps since
  the last visible message or choice. Offscreen draws do not reset it.
  Accepting a choice resets the guard. Waiting again on the same choice
  executes no instruction and does not consume its budget. Reaching the
  limit returns a typed error.
  It is an interpreter guard, not a native timeout.

**Observed cancel:** `0x4223F6` converts an unaccompanied cancel/right-button
state into result 0. `0x422006` skips the target jump for zero, clears the
targets and falls through. The terminal offers the explicit word `cancel`
on stdin and in `--choices`. Numeric 0 is invalid interactive input and
re-prompts. `Vm::choose(0)` is the corresponding host cancel operation.

Allocations use fallible reservation. Fixed capacities are bounded by the
native banks: 8192 variables, 256 array slots, at most 65537 words per
array, 5000 string slots and 8192 call-stack bytes. Literal runs are limited
to 255 bytes plus the native terminator buffer. No page-wide owned
instruction cache is built. Each page load is bounded by its actual ALD
entry size; malformed offsets and ranges return errors.

Static and executable pages share the literal-message scanner, including
two-byte character handling and unterminated-message errors. Static
decoding can stop at marked data regions and split at code labels;
execution scans the reached run without those static splits.
`ExecutablePage::data` provides bounded scenario-data reads for execution.
The static `Page` exposes its editable instruction collection through
`get`, `iter` and `edit`; it has no execution-data or offset-lookup API.

Boundary tests cover all 15 native choice targets, the 49-byte string
payload plus NUL, an exactly full 8192-byte mixed word/call stack, inclusive
text rectangles, bottom-edge newline clearing, full-cell glyph advances,
DF's static offset and X's first-NUL termination. Conditional and array
tests retain independent values before later assignments can overwrite
the wrong branch's result.

## Entry and control flow

**Observed:** WinMain passes 1 to the current-page setter at
`0x41AB1F..0x41AB21`, loads that page at `0x41AB31`, obtains its header
entry at `0x41AB5D`, then enters the dispatcher at `0x41AB67`. Page loading
uses ALD link `internal_page-1` (`0x41FDC7`). Entry-PC setup reads the
page's header-size field (`0x420267`) and adds it to the page base
(`0x41EF59`). There is no scenario-name search or game-specific entry
offset. The VM starts at link zero and obtains its offset from the decoded
header. Page IDs in traces use the same zero-based convention as `sco`.

| Command | Current semantics and native evidence |
|---|---|
| `!` | Assign through the resolved variable reference; `0x41AF94`. |
| `@` | Same-page absolute offset; `0x41B06A`. |
| `{` | Jump to its absolute target if the full word is zero; `0x41AFCC`. |
| `}` | Add its byte skip to the post-operand PC if AL is zero; `0x41B010`. A value of 256 therefore takes the zero branch. |
| `\` | Nonzero target calls; zero returns through the label marker. The native frame is seven bytes; `0x41FFEA`. |
| `%` | Nonzero value calls ALD link E at its header entry; zero restores the caller's page and PC. The native frame is thirteen bytes; `0x4200E7`. |
| `&` | Transfer to ALD link E, with the native 16-bit E+1 intermediate; `0x41B0EF`. Wrapped internal page zero is rejected. |
| `#`, `F3` | Select an address-table item with a one-based index, then read a word relative to the independent data pointer; `0x420400`, `0x4205AB`. Only reads within the loaded data page are implemented. |
| `DC`, `DS`, `DF`, `DR` | Allocate, bind, fill from the descriptor's static offset, and restore a scalar; `0x423A53`. `DF` does not add the dynamic base variable. |
| `MS`, `MM` | Store and copy byte strings; `0x41DB25`, `0x41D4F1`. |
| `NB` | Copy contiguous resolved words with memmove overlap behavior; `0x4207AC`. |
| `US`, `UG` | Save contiguous words with a five-byte block marker, then restore from the end into the requested destination. Partial restores retain the remainder; `0x41F6B7`, `0x41F71F`. Word blocks and calls share the stack limit and marker checks. |
| `T`, `R` | Set the text cursor, or advance by font height plus spacing and clear at the bottom; `0x41D410`, `0x421B51`, `0x42175A`. |
| `ZZ1`, `ZZ8` | Write 1 or 65535 to the resolved reference; `0x41E55E`. |
| `ZZ0` | Halt without evaluating the retained unread `40 7f`; `0x41EAB1`. |

**Derived safety boundary:** empty, overflowing or mismatched call frames
return typed errors. Native stack overreads and invalid pointers are not
reproduced. Each reached address is decoded there, without requiring its
membership in a static instruction index. Unreachable data is not decoded.

## Text buffering and routing

**Observed:** `0x41F563` accumulates text in `0x437B9C` through the
pointer at `0x437C9C`. It defers flushing before H or X and while a choice
is open. Normal flushing calls `0x424343` at `0x41F688`, advances the
cursor and clears the buffer. Literal extraction alone is not runtime text.

`H` (`0x41C441`) appends fullwidth unsigned decimal digits. Width zero
keeps all digits. A positive width pads with fullwidth spaces or retains
the rightmost digits. `X` (`0x41E04C`) appends a stored string up to NUL.
Both use `0x4244FD`. The VM flushes before the next non-continuation
instruction. A message's location is its first contribution.

**Observed geometry:** B3 defines message rectangles. B4 with its sixth
argument zero selects one (`0x41B8C0`, `0x4216F8`, `0x421413`); a
nonzero sixth argument draws a frame temporarily. `ZM` changes font size,
`ZL` spacing and `WV` the viewport. Initialized DATA gives region
(16,300)..(623,392), cursor (16,300), font 16 and spacing 2.

**Derived stdout policy:** a scanner flush is a message when its origin
lies inside both the active message rectangle and viewport. Other flushes
become `Host::draw` events and appear only in `--trace`. This excludes
the offscreen font warm-up and surface labels. Bitmap subtitles have no
scanner event and are not invented as lines. This rule does not render
pixels or implement glyph clipping.

A label inside the viewport but outside the message rectangle is still a
draw event. It remains available to `Host::draw` and `--trace`; it is not
discarded from the VM. The native scanner and `0x424343` draw through the
current surface state rather than classifying terminal lines. The terminal
classification above is derived from that geometry.

**Observed conversion:** `0x424343` uses the fast path at `0x4185C5`
when text mode is at most one or character delay is zero. That path always
expands compact kana. ZH's raw flag affects only delayed drawing. The
terminal uses zero character delay and compact expansion.

The fast loop converts each single-byte character through `0x424800` /
`0x42482B`, then unconditionally advances by `dword_47C538` (`0x4185C5`).
This includes ASCII and compact kana: both advance a full font cell.
The delayed loop in `0x424343` likewise adds its font-size argument for
each glyph. These paths do not use a half-font advance for single bytes.

## Text-host substitutions

All substitutions below are counted as stubs, including commands whose
numeric result is consumed by the scenario. Host effects are distinct from
implemented scenario control flow.

| Command | Native basis | Current text host |
|---|---|---|
| `ZT1`, `ZT2..5` | `0x41DF40`: set tick origin; read elapsed/100, 3*elapsed/100, 3*elapsed/50, elapsed/10 into the referenced variable. | The formulas use a virtual clock. Each VM step advances it one millisecond. Timer reads remain nonzero after sufficient execution and polling terminates. |
| `Y3` | `0x41E0CC` calls `0x42453D`; waits in 60-Hz units and returns input bits to v0. Values 10000/10001 select input-break behavior. | Normal waits advance virtual time immediately and return v0=0, the native no-key result. Mode changes are ignored. |
| `Y4` | `0x42461B`: signed Schrage division with 16807, 2836 and 127773; add 2147483647 when the difference is nonpositive. Result is trunc(state*upper/2147483647+1), narrowed to u16. | `--seed` defaults to 1; native seeds from GetTickCount. Seed 0 or 2147483647 retains state 2147483647 and can return upper+1, including wrap to zero. Six native seed sequences, 42 calls, match results and states. |
| `A`, `Y1` | `0x42162B`, `0x42175A`, `0x41E0CC`. | Acknowledge immediately and reset the text cursor. No pixels are cleared. |
| `MT`, `MV` | `0x41DC41`, `0x41DCF7`. | The text host consumes MT without a window. MV retains its word separately from effect gain; no inspected consumer was found. |
| `WW`, `WV`, `B1..4` | `0x4246B0`, `0x41B8C0`. | Retain message geometry and viewport; omit surface allocation, borders and choice-window pixels. |
| `CB`, `CC`, `CD`, `CE`, `CF`, `CL`, `CM`, `CP`, `CS` | C dispatcher `0x41BD8E`; individual handlers in the SCO opcode table. CE stores its helper result in v0 at `0x41C018`. | Evaluate arguments; omit graphics effects. CE writes v0=0, the completed result. |
| `EC`, `EE`, `EG`, `ES` | `0x41C260`. | Evaluate dynamic argument shapes; omit graphics effects. |
| `J0..4`, `G0..1`, `PF0..3`, `PW0..3`, `PC` | `0x41CDB5`, `0x41B192`, `0x41D0C6`, `0x41D1FB`, `0x41D3DF`. | Evaluate drawing/palette/fade arguments; omit device effects. PF0..3 and PW0..3 write v0=0, the uninterrupted fade result. |
| `SP`, `SS` and the other S audio commands | `0x414C42`, `0x414F4B`; [full table](audio.md#commands). | Maintain one effect and one music voice, loop/volume/query state and audio events. Text and render hosts use silent virtual time; only play creates output. |
| `ZC`, `ZM`, `ZS`, `ZE`, `ZD0..1`, `ZL`, `ZH`, `ZW`, `ZB` | `0x41E55E`. | Keep text font/spacing where used; omit colors, diagnostics and rasterization. Fast text conversion still applies. |
| `ZG` | `0x4233B0` stores a reference, not an input binding. After a successful G entry lookup, `0x42373D` increments word `[base + image_id]` through `0x423D2D`. | Retain the binding. A graphics host reports successful loads; the text-only host does not load images. |
| `QD` | `0x423080`, variable writer `0x41A5C3`, strings `0x41DE18`, arrays `0x423DED`. | Snapshot the VM's variable, descriptor, array and string banks in a run-local slot before writing v0=1. No disk access. Full checkpoint loading remains incomplete. |
| `LP` | `0x422ECF` and `0x41A65B`. | A missing slot writes v0=255 without changing the destination. An existing slot restores the requested bank range and then writes v0=0. |
| `QP` | `0x4231C3` and `0x41A6DD`. | A missing slot writes v0=255. An existing slot copies the requested live range into that slot, updates its virtual modification time, then writes v0=1. |
| `LT`, `QT` | `0x422F6D`. | A missing slot zeros six contiguous words and writes v0=255. An existing slot writes year/month/day/hour/minute/second and v0=0. Virtual local time starts at 2000-01-01 plus the host's u32 millisecond clock. |
| `ZZ3` | `0x41E55E`: GetDesktopWindow/GetClientRect and GetDeviceCaps(12). | Write three contiguous words from the host. The terminal defaults to 640×480×32, large enough for the 640×400 game window. `--desktop W,H,BPP` overrides this answer. No platform query or subprocess is needed. |
| `IK` modes 0,1,2,3,6 | `0x41C615`, `0x422950`. | Host waiting modes 0/1 return left-confirm, 16. Polling modes return no keys, 0. |
| `IM` | `0x41C615`. | Obtain logical client x/y and native button mask from the host. Caller-provided input files supply values. Unmatched pointer locations fail. |

**Derived pointer-input boundary:** `--input <file>` supplies UTF-8 lines
`page:0xoffset x,y,buttons`. Page numbers are zero-based ALD links; offsets
are hexadecimal. Blank lines and `#` comments are allowed. Each address
has one answer, reused on every visit. Duplicate addresses are rejected.
Button masks use the native values (16 left, 32 right). An unmatched IM
returns `HostUnavailable`. The terminal has no built-in game identity,
coordinates or page offsets. All supplied IM results count as stubs.
The [game inventory](../games/kichikuou-rance.md) describes its input fixture.

**Observed input states:** IM at `0x41CB82` leaves x/y/v0 unchanged
when an active window's pointer is outside the client. Inactive input
leaves x/y unchanged and clears v0. `Host::pointer_sample` distinguishes
these from a sampled position; its default preserves the existing
`Host::pointer` interface. Live hosts pump events at input polls. Those
polls reset the silent-loop budget so a player may leave a title or map
idle. Headless hosts retain the instruction limit.

**Observed image counters:** ZG's reference is resolved to the descriptor's
fixed bank and offset, without adding its dynamic index. A missing array
falls back to the scalar bank. Successful loads increment a u16 counter
with wrapping; missing links and image zero do not increment it. The host
reports allocation bounds instead of reproducing unchecked native writes.
The stored reference is zero-extended (`0x4233B0`), so no word value,
including 65535, disables an established binding. An out-of-bank binding
remains stored and reports bounds when a later successful load uses it.

The desktop host uses real ticks and implements Y3 through `Host::wait`.
The default wait still advances the virtual clock immediately. Special
values 10000/10001 are passed to the host without writing v0. See
[desktop input](desktop.md) and [drawing time](time.md).

**Observed desktop-result consumers:** on the covered startup paths, ZZ3 at
link 11 `0x100B` writes v1/v2/v3. Width v1 has no CALI read before
link 35 `0x9F` overwrites it for a graphic ID. The title's hitbox routine
at `0xF76` later assigns v1 at `0xF7B`. Height v2 has no CALI read before
link 11 `0x2F0` overwrites it.
Depth v3 is read twice in the single expression at `0x1010`:
`(v671 < 210) * (v3 != 8) + (v3 == 8)`. There are no other reads of these
ZZ3 values before link 33 `0xABD` overwrites v3 on these paths.
Both 32-bpp answers take the same depth branch;
the width and height do not affect it. This does not establish identical
behavior for every desktop depth or scenario path. A missing capability
in a different host returns `HostUnavailable`, separately from memory bounds.

**Observed slot and partial-transfer rules:** `0x422D00` maps slot 0 to 1
and clamps numbers above 26 to 26. All five commands share this mapping.
Scalar LP/QP transfer N words at the variable's raw bank index. A current
array descriptor instead selects `0x4241ED`/`0x424157`: the saved array is
sought by slot, the file offset is the live base value plus the static
offset in **bytes**, and the transfer length is N **bytes**. The live memory
offset is still in words. These units are preserved. QD serializes only
the allocated N words, excluding DC's two extra words. A saved array that
does not exist leaves the data unchanged; LP/QP still return 0/1. Transfers
outside an implemented bank return a bounds error; native memory overreads
and transfers into another serialized section are not reproduced.

**Observed turn-save branch:** QD(1) at link 33 `0xBB` creates the slot.
LP(1) at `0x9EE` now returns zero. The condition immediately afterward
therefore executes both QP at `0xA00` and `0xA09`, matching the same native
filename table at `0x479258`. Later queries see those changes. Before any
QD, the run still starts with no save data.

**Derived benchmark host answers:** an input line `page:0xoffset timer=N`
overrides the measured result at that ZT read through `Host::timer`.
Unmapped reads retain the native formulas above. The game's default input
fixture supplies 1 at link 6 `0xA5` and `0x149`, matching the native
graphics and CPU measurements on the recorded modern hardware. These
values become v671/v672 independently of the virtual instruction cost.
The loops, drawing calls and RNG calls still execute. These are environment
answers, not claims about emulated device speed. The engine cannot tell a
benchmark read from any other ZT read, and the CLI carries no game
addresses, so the answers belong to the input file. A run without them keeps
the virtual clock, and link 34 `0x70C`, `0x809` and `0x826` may take a
different animation branch than the original.

The values feed link 11 `0x1010` (depth warning), link 34 `0x70C`
(`v672 < 200 && v671 < 200`), `0x809` (`v672 < 230 && v671 < 200`),
and `0x826` (`v672 < 135 && v671 < 180`). Link 1 `0xBC3` / `0xBD5`
compare `v671 / v670` with 2 / 3. With v670=45 and v671=1,
neither assignment changes the initialized v225=2.

**Inferred environment:** the virtual clock, seed and absence of key presses
define a reproducible terminal run. They are not measurements of native
elapsed time or an assertion that every environment takes identical paths.
Startup performance variables use explicit host measurements. The native
clock is not frozen in the runtime comparison; its initial random seed and
timer baseline are recorded and supplied to the terminal. Its virtual
elapsed time is a substitution, not a native scheduling model.

## Font selection

**Observed:** `0x418074` creates the font at the CreateFontA call site
`0x418167`. Its LOGFONT parameters are negative message height, half that
height as width, zero escapement/orientation, weight 600, zero italic,
underline and strikeout, SHIFTJIS_CHARSET (128), default output/clipping
precision, DEFAULT_QUALITY (0), and pitch/family 0.
Quality zero does not explicitly disable antialiasing.

The requested face points at `0x482E84`, which contains a stale file-search
buffer. Recorded requests include `*.ALD` and suffixes ending in that
pattern. Copying the CreateFontA argument bytes, inspecting the same global
at each image checkpoint, and GetObjectW on the selected HFONT establish
that these are actual requested names. GetTextFaceW reports **MS PGothic**
after the Windows font mapper resolves those LOGFONT fields. The recorded
TEXTMETRIC weight is 700 despite the request for 600.

**Derived host choice:** the pixel host defaults to MS PGothic and accepts
`--font` as an explicit caller choice. It enumerates installed Japanese
faces, selects the requested face with the native LOGFONT fields, and checks
the selected face. A missing face or substitution is an error naming the
face. No lookup is made using the stale search pattern. No font file is
shipped. Windows GDI draws into an 8-bit memory DIB with its palette; the
font path retains the platform rasterizer and colour translation.
Non-Windows font rasterization is incomplete and returns an explicit error.

**Observed:** the fast path maps ASCII and compact kana through `0x42482B`.
ASCII maps to the first table entry, a fullwidth space. The terminal keeps
ASCII bytes in its textual output; the pixel host applies the native mapping.
Custom bitmap glyphs in the EB9F..EC9D ranges are incomplete.

See [indexed graphics](graphics.md) for drawing commands and palette state.

## Current limits

`run` accepts `--trace`, `--max-lines`, `--step-limit`, `--encoding`,
`--choices`, `--seed`, `--clock-baseline`, `--desktop` and `--input`.
See [CLI usage](../cli.md).
Coverage reports executed instructions and commands, messages, draws,
choices, seed, clock baseline, stub calls and unimplemented attempts,
including on failure. Unknown effects fail explicitly.

**Observed comparison:** JP-CD and JP-update each match 221/221 visible
raw message buffers and 5/5 option labels up to the first menu. With
`--choices 5`, each matches 235/235 messages and 10/10 labels through the
next menu. M1 checks the literal source fragments. H/X-composed messages
also match their complete native buffers. The first menus are both at
link 13, offset `0x450`. Counts and hashes are in the
[game inventory](../games/kichikuou-rance.md).

Each run also produces 63 scanner draw buffers outside the message region.
All match the native recording, including the six graphics/CPU labels
using the fixture's 1/1 host answers. This compares scanner bytes, not
rendered pixels, glyph clipping or native scheduling on other paths.

**Incomplete:** other scenario branches and pointer screens; execution of
the changed JP-update page 50; configurable string dimensions; native
diagnostic dialogs and unchecked-memory behavior; unimplemented commands;
cross-page data reads; delayed glyph timing; graphics outside the documented
[headless subset](graphics.md) and audio; persistent
saves/settings; and a full playthrough. Static M1 decoding still requires
constant-dependent layouts. Runtime decoding handles the reached dynamic
forms. Desktop values are portable host answers, not native measurements.
