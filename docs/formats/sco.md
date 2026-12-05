# SCO scenario pages (System 3.5)

M1 reads the Japanese Kichikuou Rance JP-CD and JP-update archives. Both
contain 201 pages. Scenario execution belongs to M2.

**Observed** identifies sample bytes or original machine instructions.
**Derived** identifies a relationship established from those observations.
**Inferred** identifies a static code/data interpretation that the file does
not explicitly describe. Safety checks below are decoder policy; they do
not assert that the original executable checks malformed input.

## Evidence identity

**Observed:** the JP-CD `SYSTEM35.EXE` is 274,432 bytes, SHA-256
`ac99fbcd47ae1ad1f8a6d16f55e76d8ca903ecc20f6172ddb7058b3822b01811`.
Every native address below refers to this executable. The main dispatcher
starts at `0x41AD3E`; `0x41AE17` dispatches through the table at `0x41AE20`.
The nondefault top-level commands are `! # $ % & @`, `A` through `Z`,
`\`, `]`, `{`, and `}`. Labels have no separate opcode.

**Observed:** operand helpers are byte `0x41F126`, LE16 `0x41F135`,
LE32 `0x41F148`, CALI `0x41F159`, terminated variable reference `0x41F4D5`,
and assignment variable `0x41F521`. The signatures below follow handler
calls and the dispatch tables, rather than the order of decompiler cases.
The static export covered 197 functions/fragments and 12,413 instruction
or data heads. All 39,688 exported bytes, 18 dispatch/classification tables,
and the compact-kana table matched the original PE bytes.

The [ADV language reference](https://github.com/kichikuou/xsys35c/blob/master/docs/adv_language.adoc)
and that project's compiler/decompiler were read as format references.
Later System 3.x commands are not evidence that this executable supports them.

## Header

**Observed:** all 402 tested pages have the following `S350` header. No
other magic or header-size variant is accepted.

| Offset | Width | Meaning | Evidence |
|---:|---:|---|---|
| 0 | 4 | `S350` | Native comparison at `0x41FA71`; samples agree. |
| 4 | LE32 | Header size: 32 | Copied at `0x41FA89`; used as initial PC at `0x420267`. |
| 8 | LE32 | Exact page byte length | Copied at `0x41FA8F`; used by scenario cache accounting. |
| 12 | LE32 | Zero-based page ID | Copied at `0x41FA95`; agrees with ALD link in every sample. |
| 16 | LE16 | Source-name byte length | Derived from all sample names; native reader ignores this word. |
| 18 | variable | Source name in the system code page | Native `lstrcpynA` at `0x41FA9E`, maximum 14 non-NUL bytes. |
| after name | variable | Header padding | All observed padding bytes are zero; encoder preserves them. |

**Observed:** source-name lengths are 5 through 12 in both archives.
**Derived:** checking the actual input length before names or padding bounds
allocations independently of header counts. Unsupported magic, truncated
fields, a name outside the header, or an inconsistent file length is a typed
error. Unsupported-magic errors include the four input bytes.

## Operand encodings and CALI

| Signature | Encoding | Native evidence |
|---|---|---|
| `E` | Postfix CALI expression, including final `7f` | `0x41F159` |
| `V` | Variable index without terminator | `0x41F521` |
| `R` | Variable index plus one retained suffix byte | `0x41F4D5` |
| `u8` | One raw byte, including numeric selectors | `0x41F126` |
| `u32` | Four little-endian bytes | `0x41F148` |
| `S:` | Colon-terminated byte string; double-byte pairs stay intact | MS `0x41DB25`, MT `0x41DC41` |

**Observed:** V/R read one byte when bit 6 is clear, with index `b & 3f`.
When bit 6 is set they read another byte, with index
`((b & 3f) << 8) | next`. They do not require bit 7. R then consumes one
unchecked byte, normally `7f`. The decoder retains width, high bit and
suffix; re-encoding does not normalize permissive native representations.

**Observed:** CALI uses a 256-byte classification table at `0x437CB8`, then
dispatches at `0x41F1A5` through `0x41F1B0`. It is a flat postfix language.

| First byte | Remaining bytes | Meaning |
|---|---|---|
| `00..3f` | one | Big-endian 14-bit integer; noncanonical small values are preserved. |
| `40..73` | none | Integer `b & 3f`, values 0 through 51. |
| `74 75 76` | none | Binary AND, OR, XOR. |
| `77 78 79 7a` | none | Multiply, divide, add, subtract. |
| `7b 7c 7d 7e` | none | Equal, less, greater, not equal. |
| `7f` | none | End of expression. |
| `80..bf` | none | Variable `b & 3f`. |
| `c0..ff` | one | Variable `((b & 3f) << 8) | next`. |

**Observed:** `c0` is a two-byte variable encoding here. It does not introduce
an array, recursion or later-version operators. The eleven binary operations
consume two values. Addition/multiplication saturate at 65535; subtraction
saturates at zero; division by zero gives zero. Those rules are used only
to resolve constant operand layouts in M1, not to execute a scenario.

**Derived:** flat tokens preserve encoding widths and avoid recursive
allocation, formatting and destruction. The decoder bounds pending operands
at 256, rejects stack underflow, and requires exactly one result at `7f`.
Every retained instruction, token, mark and data-table entry is bounded by
bytes actually present in the page. Native CALI has no equivalent checks.

## Control flow, choices and unread encoding

**Derived from the native handlers:** offsets include the header and refer
to the start of the same page. `@ u32` jumps. `\ u32` calls a label;
`\ 0` returns. `{ E u32` branches when the 16-bit result is zero.
`} E u8` branches by the raw byte distance from the PC after that byte,
but tests only the result's low eight bits (`0x41B015`). M1 preserves this
encoding; it does not correct that native condition behavior.

`& E` jumps to ALD link E. `% E` calls link E, except `% 0` returns.
The loader uses internal one-based page numbers and starts at header size.
Page-call expressions remain expressions; validating a dynamically selected
page requires execution and the caller's complete page inventory.

The first `$` reads a same-page target (`0x421F52`). The next `$` has no
operand and captures accumulated choice text (`0x421FA4`). `]` displays the
choices (`0x422006`). Ordinary messages and H/X insertions can occur inside
a choice; the decoder keeps their order instead of treating the item as an
opaque string.

**Derived decoder policy:** code targets must be inside the body and on a
record boundary. EOF is not an instruction. Targets inside a message split
it at native character boundaries, including backward targets discovered
later. A target inside a double-byte pair, command operand, or data region
is an error. The source page and byte offset accompany all operand errors.
`ConflictingTarget` reports the command or table record that supplied the
reference, rather than the following PC or the target address.

**Observed native ZZ0:** `0x41EAB1` reads the raw mode; table `0x41EAE0`
selects `0x41EB04`, which posts window close and reaches `0x41EDDC` without
reading a CALI operand. **Observed file encoding:** the Japanese pages retain
`40 7f` after `5a 5a 00`. **Derived representation:** one ZZ0 record has
three bytes of native encoding, zero native operands, and two attached
unread bytes. Disassembly explicitly prints `unread: 40 7f`. The encoder
retains them. Only this observed unread shape is accepted. A future VM must
never evaluate these bytes as an operand.

**Observed conditional operand layouts:** O reads E, then E when that value
is zero or R otherwise (`0x41CE2A`). SV selects R when the first E's bit 2
is set, E otherwise (`0x414D5A`). Constant arithmetic is folded with the
native u16 rules. For a dynamic value, a canonical variable plus `7f` has
the same extent in both alternatives; other shapes return a typed
runtime-dependent-layout error. EE/EG (`0x41C260`) read four additional E
operands only when the first E is at most 20. A constant greater than 20
retains only the first E; an unknown first value is a typed layout error.

## Messages and code pages

**Observed:** scanner `0x41F563` groups ASCII space and bytes `80..ff`.
`80..9f` and `e0..ff` consume two bytes; `a0..df` consume one. The second
byte is never dispatched as an opcode or delimiter. Other ASCII ends the
run. Zero is an unknown opcode, not EOF or an empty-message instruction.
A dangling pair or a message with no following command reports
`UnterminatedMessage` at the start of the message run.

**Observed:** display helper `0x42482B` maps `a0..dd` through the kana table
at `0x44A260`; space, `de` and `df` map to full-width space. This is the
compact-text mapping. The ZH-controlled per-character display state can
bypass it, so static expansion does not claim to reproduce every rendering
state. Raw message bytes are always retained. MS/MT strings are displayed
as their raw code-page strings in the disassembler.

**Derived CLI behavior:** default decoding is Shift_JIS. `--encoding` selects
the caller's display code page, including the header source-name display.
It does not alter scanner boundaries or raw bytes. `--name` keeps strict,
exact Shift_JIS decoding of the ALD entry name, as in `ald`; it does not
trim, case-fold or accept replacement characters for invalid bytes.
Variable operands show R/V form, byte/word width, high bit and R's raw
suffix, for example `R(v1,byte,high-bit=0,suffix=55)`. A closed output pipe
exits quietly with success. `sco text` emits page ID, hexadecimal offset, `text`/`choice`, quoted
decoded text, and raw hex. Adjacent message label fragments are combined;
commands such as H/X still divide static text events. This is code order,
not an executed transcript or a substitution of dynamic strings.

## Explicit data regions

**Observed:** `# u32 E` at `0x420400` sets
`data_ptr = page_base + LE32(page_base + table_offset + 4 * (index - 1))`.
Its index is one-based. It does not move the code PC, store a table length,
or read a sentinel. F1 (`0x420462`) reads NUL-terminated strings from that
pointer; F2/F3/F4/F5 read or copy LE16 values. Their argument signatures are
listed below. Data strings are not ordinary message events.

**Inferred from the tested layouts:** all six explicit tables and eleven
data blocks are forward-addressed. A table ends at its earliest forward
data target or another already identified boundary; each item is a valid
LE32 page offset. Data blocks extend to the next explicit table/data/code
boundary or EOF. This interpretation accounts for every byte of both SAs.
It is checked against F1/F3 uses and record/string counts, not guessed after
an unknown opcode. Backward or otherwise ambiguous data layouts have not
been established and are not silently resynchronized.

## Opcode signatures and coverage

**Observed:** the table below lists native fixed selector/state branches,
not distinct top-level opcodes. The addresses identify handlers whose
operand reads were inspected. **Derived:** signature shorthand follows the
helper calls above. `[]` on EE/EG means the index-dependent four E operands;
`(E|R)` follows the O/SV rules above. Counts come from decoding every page
once, including unreachable code. Zero means statically known only.

**Derived decoder policy:** for a recognized family, preserve the raw
selector and follow the original handler's statically settled consumption,
including its default branch. This rule keeps the same byte boundaries
across all families. Unknown top-level opcodes remain typed errors. No
later runtime is used to fill gaps. Decoding a diagnostic branch does not
implement its diagnostic or promise that the original can execute it safely.
`Opcode::is_native_default` reports these commands, and `sco disasm` marks
them `native-default`, so a corrupt selector that happens to land in a
default branch stays visible. No command in JP-CD or JP-update takes a
default branch.

The following complete default-path inventory supplements the fixed branches
below. **Observed:** the addresses identify selector/default paths and
operand reads in the pinned executable. **Derived:** the signatures count
bytes after the named selector. Synthetic cases check exact boundaries and
byte-identical re-encoding, including raw 00/ff boundaries where applicable.

| Family / selector | Default consumption | Native evidence |
|---|---|---|
| B outside 1..4 | 6 E | Six reads `0x41B90A..0x41B941` precede mode dispatch; default `0x41BA07`. |
| C unknown subtype | 2 E | Reads `0x41BD9F/0x41BDAC` precede dispatch; default `0x41C21D`. |
| D unknown subtype | none | Diagnostic/return `0x423C5B`. |
| E unknown subtype | E | Index read `0x41C276`; default `0x41C42C`. |
| F outside 1..5 | none | Range test `0x420715`; default `0x420755`. |
| I unknown subtype | none | Comparison chain ends at `0x41CDAE`. |
| IK any raw mode | none after mode | Read `0x41C687`; default `0x41CAE7`. |
| J any mode except 4 | 2 E | Test `0x41CDC7`; reads `0x41CDE3/0x41CDEB`. Mode 4 has none. |
| L unknown subtype | none | Diagnostic `0x41B2DE`. |
| M unknown subtype | none | Default `0x41DE06`. |
| N unknown subtype | none | Default `0x4213E0`. |
| ND unknown subtype | none | Default `0x421137`. |
| P unknown subtype | none | Default `0x41D409`. |
| PF outside 2/3 | E | First read `0x41D0CE`; only 2/3 read another E. |
| PW outside 2/3 | E | First read `0x41D203`; only 2/3 read another E. |
| Q unknown subtype | none | Default `0x41B3C3`. |
| S unknown subtype | none | Return `0x414F73`. |
| SA any raw mode | E after mode | Unconditional read `0x414E01`. |
| SF any raw mode | none after mode | Mode read `0x414AF4`, no later operand read. |
| SI any raw mode | none after mode | Mode read `0x414B45`, no later operand read. |
| U unknown subtype | none | Diagnostic call `0x41FA1F`, then return. |
| UC any raw mode | E after mode | Unconditional read `0x41F924`. |
| V unknown subtype | none | Return to dispatcher at `0x41B807`. |
| W unknown subtype | none | Default `0x4247F3`. |
| Z unknown subtype | none | Diagnostic call `0x41EDDF`, then return. |
| ZD outside 0/1 | none | Default `0x41E709` jumps to `0x41E783`. |
| ZT outside 0..5 | E | Default `0x41EA4D`; mode 1 also reads E, others read R. |
| ZZ outside 0..8 | none | Default `0x41EDD8`; ZZ0's attached unread bytes follow the separate rule above. |

**Observed:** Y always reads 2 E (`0x41E0D5/0x41E0DE`); ZC always reads
2 E (`0x41E618/0x41E620`), including unknown operation values. B's six
reads happen before a mode-dependent stack-table lookup. Accepting its
consumption does not reproduce that unchecked lookup. S/V defaults have no
command action. U/Z call diagnostic helper `0x426BFE`, which may show a
MessageBox; choosing No posts `WM_CLOSE`. These are not all silent no-ops.

**Observed G conditional default:** after the raw mode and first E,
`0x41B1C8` tests the full u16 result. Modes 02..ff except 53 (GS) read a
second E at `0x41B1E7` only when the first result is zero. **Derived M1
policy:** fold a constant first E using native u16 arithmetic; zero reads
another E and nonzero does not. A dynamic first E returns typed
`InvalidOperand("runtime-dependent operand layout")` at the G start.
M1 does not guess runtime variables. G0, G1 and GS keep their fixed layouts.

The 161 listed branches comprise 88 used branches and 73 static-only branches in each SA.

| Branch | Prefix hex | Native signature | Handler | JP-CD | JP-update |
|---|---|---|---|---:|---:|
| `!` | `21` | `V E` | `0x0041AF94` | 38028 | 38029 |
| `#` | `23` | `u32 E` | `0x00420400` | 101 | 101 |
| `$ open` | `24` | `u32` | `0x00421F52` | 791 | 791 |
| `$ close` | `24` | `none` | `0x00421FA4` | 791 | 791 |
| `%` | `25` | `E` | `0x004200E7` | 10582 | 10582 |
| `&` | `26` | `E` | `0x0041B0EF` | 26 | 26 |
| `@` | `40` | `u32` | `0x0041B06A` | 3884 | 3884 |
| `\` | `5c` | `u32` | `0x0041FFEA` | 156732 | 156732 |
| `]` | `5d` | `none` | `0x00422006` | 189 | 189 |
| `{` | `7b` | `E u32` | `0x0041AFCC` | 9128 | 9128 |
| `}` | `7d` | `E u8` | `0x0041B010` | 0 | 0 |
| `A` | `41` | `none` | `0x0041B12F` | 15 | 15 |
| `B1` | `42 01` | `E E E E E E` | `0x0041B8C0` | 7 | 7 |
| `B2` | `42 02` | `E E E E E E` | `0x0041B8C0` | 13 | 13 |
| `B3` | `42 03` | `E E E E E E` | `0x0041B8C0` | 22 | 22 |
| `B4` | `42 04` | `E E E E E E` | `0x0041B8C0` | 26 | 26 |
| `CB` | `43 42` | `E E E E E` | `0x0041C13B` | 19 | 19 |
| `CC` | `43 43` | `E E E E E E` | `0x0041BE30` | 261 | 261 |
| `CD` | `43 44` | `E E E E E E E E E E` | `0x0041C032` | 0 | 0 |
| `CE` | `43 45` | `E E E E E E E E E` | `0x0041BF88` | 1 | 1 |
| `CF` | `43 46` | `E E E E E` | `0x0041C193` | 101 | 101 |
| `CL` | `43 4c` | `E E E E E` | `0x0041C0EF` | 2 | 2 |
| `CM` | `43 4d` | `E E E E E E E E E` | `0x0041BEF5` | 14 | 14 |
| `CP` | `43 50` | `E E E` | `0x0041C1E8` | 0 | 0 |
| `CS` | `43 53` | `E E E E E E E` | `0x0041BE89` | 99 | 99 |
| `DC` | `44 43` | `E E E` | `0x00423A53` | 5 | 5 |
| `DF` | `44 46` | `R E E` | `0x00423A53` | 4 | 4 |
| `DR` | `44 52` | `R` | `0x00423A53` | 0 | 0 |
| `DS` | `44 53` | `R R E E` | `0x00423A53` | 108 | 108 |
| `EC` | `45 43` | `E` | `0x0041C260` | 108 | 108 |
| `EE` | `45 45` | `E [E E E E]` | `0x0041C260` | 0 | 0 |
| `EG` | `45 47` | `E [E E E E]` | `0x0041C260` | 0 | 0 |
| `ES` | `45 53` | `E E E E E E` | `0x0041C260` | 0 | 0 |
| `F1` | `46 01` | `E E` | `0x00420462` | 7 | 7 |
| `F2` | `46 02` | `R E` | `0x0042051D` | 0 | 0 |
| `F3` | `46 03` | `R E` | `0x004205AB` | 194 | 194 |
| `F4` | `46 04` | `R E` | `0x00420605` | 0 | 0 |
| `F5` | `46 05` | `R E` | `0x00420679` | 0 | 0 |
| `G0` | `47 00` | `E` | `0x0041B192` | 803 | 803 |
| `G1` | `47 01` | `E E` | `0x0041B192` | 121 | 121 |
| `GS` | `47 53` | `E R` | `0x00423899` | 0 | 0 |
| `H` | `48` | `u8 E` | `0x0041C441` | 342 | 342 |
| `IA` | `49 41` | `E` | `0x0041C615` | 0 | 0 |
| `IC` | `49 43` | `E R` | `0x0041C615` | 5 | 5 |
| `IK` | `49 4b` | `u8` | `0x0041C615` | 13 | 13 |
| `IM` | `49 4d` | `R R` | `0x0041C615` | 234 | 234 |
| `IZ` | `49 5a` | `E E` | `0x0041C615` | 8 | 8 |
| `J0` | `4a 00` | `E E` | `0x0041CDB5` | 232 | 232 |
| `J1` | `4a 01` | `E E` | `0x0041CDB5` | 39 | 39 |
| `J2` | `4a 02` | `E E` | `0x0041CDB5` | 0 | 0 |
| `J3` | `4a 03` | `E E` | `0x0041CDB5` | 0 | 0 |
| `J4` | `4a 04` | `none` | `0x0041CDB5` | 0 | 0 |
| `K` | `4b` | `none` | `0x0041B27B` | 0 | 0 |
| `LD` | `4c 44` | `E` | `0x00422DC6` | 10 | 10 |
| `LP` | `4c 50` | `E R E` | `0x00422ECF` | 25 | 25 |
| `LT` | `4c 54` | `E R` | `0x00422F6D` | 1 | 1 |
| `MA` | `4d 41` | `E E` | `0x0041D7D8` | 14 | 14 |
| `MC` | `4d 43` | `E E` | `0x0041D844` | 2 | 2 |
| `MH` | `4d 48` | `E E E` | `0x0041D916` | 6 | 6 |
| `MI` | `4d 49` | `E` | `0x0041DDBD` | 0 | 0 |
| `MM` | `4d 4d` | `E E` | `0x0041D8D9` | 937 | 937 |
| `MP` | `4d 50` | `E E` | `0x0041DBA7` | 23 | 23 |
| `MS` | `4d 53` | `E S:` | `0x0041DB25` | 1337 | 1337 |
| `MT` | `4d 54` | `S:` | `0x0041DC41` | 1 | 1 |
| `MV` | `4d 56` | `E` | `0x0041DCF7` | 1 | 1 |
| `N+` | `4e 2b` | `R E E` | `0x0042075A` | 0 | 0 |
| `NB` | `4e 42` | `R R E` | `0x004207AC` | 12 | 12 |
| `NC` | `4e 43` | `R E` | `0x0042081F` | 4 | 4 |
| `ND+` | `4e 44 2b` | `E E E` | `0x00420DCB` | 0 | 0 |
| `ND-` | `4e 44 2d` | `E E E` | `0x00420E64` | 0 | 0 |
| `ND*` | `4e 44 2a` | `E E E` | `0x00420EFD` | 0 | 0 |
| `ND/` | `4e 44 2f` | `E E E` | `0x00420F96` | 0 | 0 |
| `NDA` | `4e 44 41` | `E E` | `0x00420ABB` | 0 | 0 |
| `NDC` | `4e 44 43` | `E E` | `0x0042088C` | 0 | 0 |
| `NDD` | `4e 44 44` | `R E` | `0x004208EB` | 0 | 0 |
| `NDH` | `4e 44 48` | `E E` | `0x00420C3D` | 0 | 0 |
| `NDM` | `4e 44 4d` | `E E` | `0x00420956` | 0 | 0 |
| `NH` | `4e 48` | `R R R E E` | `0x0042119B` | 0 | 0 |
| `NL` | `4e 4c` | `R R R E E` | `0x00421254` | 0 | 0 |
| `NR` | `4e 52` | `R E` | `0x0042130D` | 0 | 0 |
| `NS` | `4e 53` | `R E E` | `0x00421149` | 0 | 0 |
| `O` | `4f` | `E (E|R)` | `0x0041CE2A` | 0 | 0 |
| `PC` | `50 43` | `E` | `0x0041D3DF` | 72 | 72 |
| `PG` | `50 47` | `R E E` | `0x0041D330` | 0 | 0 |
| `PP` | `50 50` | `R E E` | `0x0041D389` | 0 | 0 |
| `PS` | `50 53` | `E E E E` | `0x0041D064` | 0 | 0 |
| `PF0` | `50 46 00` | `E` | `0x0041D0C6` | 647 | 647 |
| `PF1` | `50 46 01` | `E` | `0x0041D0C6` | 643 | 643 |
| `PF2` | `50 46 02` | `E E` | `0x0041D0C6` | 0 | 0 |
| `PF3` | `50 46 03` | `E E` | `0x0041D0C6` | 0 | 0 |
| `PW0` | `50 57 00` | `E` | `0x0041D1FB` | 20 | 20 |
| `PW1` | `50 57 01` | `E` | `0x0041D1FB` | 19 | 19 |
| `PW2` | `50 57 02` | `E E` | `0x0041D1FB` | 0 | 0 |
| `PW3` | `50 57 03` | `E E` | `0x0041D1FB` | 0 | 0 |
| `QB` | `51 42` | `E E R E` | `0x00423353` | 0 | 0 |
| `QC` | `51 43` | `E E` | `0x00423261` | 10 | 10 |
| `QD` | `51 44` | `E` | `0x00423080` | 1 | 1 |
| `QP` | `51 50` | `E R E` | `0x004231C3` | 3 | 3 |
| `QT` | `51 54` | `E R` | `0x00422F6D` | 0 | 0 |
| `R` | `52` | `none` | `0x0041B3E2` | 59574 | 59574 |
| `SA` | `53 41` | `u8 E` | `0x00414DF8` | 0 | 0 |
| `SC` | `53 43` | `R` | `0x00414BBA` | 2 | 2 |
| `SF` | `53 46` | `u8` | `0x00414AF4` | 0 | 0 |
| `SI` | `53 49` | `u8` | `0x00414B45` | 0 | 0 |
| `SL` | `53 4c` | `E` | `0x00414B92` | 2 | 2 |
| `SM` | `53 4d` | `E` | `0x00414DCB` | 4 | 4 |
| `SO` | `53 4f` | `R` | `0x00414E5F` | 0 | 0 |
| `SP` | `53 50` | `E E` | `0x00414C42` | 4 | 4 |
| `SQ` | `53 51` | `E E E` | `0x00414D0B` | 2 | 2 |
| `SR` | `53 52` | `E R` | `0x00414F09` | 6 | 6 |
| `SS` | `53 53` | `E` | `0x00414F4B` | 1245 | 1245 |
| `ST` | `53 54` | `E` | `0x00414C7D` | 0 | 0 |
| `SU` | `53 55` | `R R` | `0x00414CA8` | 0 | 0 |
| `SV` | `53 56` | `E (E|R)` | `0x00414D5A` | 0 | 0 |
| `SW` | `53 57` | `R E E E` | `0x00414E98` | 1 | 1 |
| `T` | `54` | `E E` | `0x0041D410` | 83 | 83 |
| `UC` | `55 43` | `u8 E` | `0x0041F8D6` | 0 | 0 |
| `UG` | `55 47` | `R E` | `0x0041F8D6` | 7 | 7 |
| `UR` | `55 52` | `R` | `0x0041F8D6` | 0 | 0 |
| `US` | `55 53` | `R E` | `0x0041F8D6` | 7 | 7 |
| `VC` | `56 43` | `E E E E E E E` | `0x0041B48C` | 0 | 0 |
| `VF` | `56 46` | `none` | `0x004155E1` | 0 | 0 |
| `VG` | `56 47` | `E E E E` | `0x0041B61D` | 0 | 0 |
| `VH` | `56 48` | `E E E E E E` | `0x0041B6F2` | 0 | 0 |
| `VP` | `56 50` | `E E E E E E` | `0x0041B51B` | 0 | 0 |
| `VR` | `56 52` | `E E R` | `0x0041B75F` | 0 | 0 |
| `VS` | `56 53` | `E E E E E` | `0x0041B582` | 0 | 0 |
| `VV` | `56 56` | `E E` | `0x0041B6C5` | 0 | 0 |
| `VW` | `56 57` | `E E R` | `0x0041B7B4` | 0 | 0 |
| `WM` | `57 4d` | `E E` | `0x004246B0` | 0 | 0 |
| `WV` | `57 56` | `E E E E` | `0x004246B0` | 3 | 3 |
| `WW` | `57 57` | `E E E` | `0x004246B0` | 3 | 3 |
| `X` | `58` | `E` | `0x0041E04C` | 300 | 300 |
| `Y` | `59` | `E E` | `0x0041E0CC` | 434 | 434 |
| `ZB` | `5a 42` | `E` | `0x0041E600` | 16 | 16 |
| `ZC` | `5a 43` | `E E` | `0x0041E618` | 125 | 125 |
| `ZE` | `5a 45` | `E` | `0x0041E788` | 1 | 1 |
| `ZF` | `5a 46` | `E` | `0x0041E7B3` | 0 | 0 |
| `ZG` | `5a 47` | `R` | `0x0041E7DE` | 1 | 1 |
| `ZH` | `5a 48` | `E` | `0x0041E806` | 0 | 0 |
| `ZL` | `5a 4c` | `E` | `0x0041E840` | 0 | 0 |
| `ZM` | `5a 4d` | `E` | `0x0041E86B` | 2435 | 2435 |
| `ZS` | `5a 53` | `E` | `0x0041E891` | 1 | 1 |
| `ZW` | `5a 57` | `E` | `0x0041EA89` | 2 | 2 |
| `ZD0` | `5a 44 00` | `E` | `0x0041E6E4` | 2 | 2 |
| `ZD1` | `5a 44 01` | `E` | `0x0041E6E4` | 1 | 1 |
| `ZT0` | `5a 54 00` | `R` | `0x0041E8B7` | 1 | 1 |
| `ZT1` | `5a 54 01` | `E` | `0x0041E8B7` | 4 | 4 |
| `ZT2` | `5a 54 02` | `R` | `0x0041E8B7` | 0 | 0 |
| `ZT3` | `5a 54 03` | `R` | `0x0041E8B7` | 0 | 0 |
| `ZT4` | `5a 54 04` | `R` | `0x0041E8B7` | 0 | 0 |
| `ZT5` | `5a 54 05` | `R` | `0x0041E8B7` | 9 | 9 |
| `ZZ0` | `5a 5a 00` | `none` | `0x0041EAB1` | 2 | 2 |
| `ZZ1` | `5a 5a 01` | `R` | `0x0041EAB1` | 0 | 0 |
| `ZZ2` | `5a 5a 02` | `E` | `0x0041EAB1` | 0 | 0 |
| `ZZ3` | `5a 5a 03` | `R` | `0x0041EAB1` | 1 | 1 |
| `ZZ4` | `5a 5a 04` | `R` | `0x0041EAB1` | 0 | 0 |
| `ZZ5` | `5a 5a 05` | `R` | `0x0041EAB1` | 0 | 0 |
| `ZZ6` | `5a 5a 06` | `R` | `0x0041EAB1` | 0 | 0 |
| `ZZ7` | `5a 5a 07` | `R` | `0x0041EAB1` | 0 | 0 |
| `ZZ8` | `5a 5a 08` | `R` | `0x0041EAB1` | 0 | 0 |

## Regression and external comparison

| Build | Pages / byte-identical roundtrips | Records | Commands | Message fragments | Static text events | Tables / data blocks |
|---|---:|---:|---:|---:|---:|---:|
| JP-CD | 201 / 201 | 413,411 | 291,121 | 122,273 | 122,238 | 6 / 11 |
| JP-update | 201 / 201 | 413,412 | 291,122 | 122,273 | 122,238 | 6 / 11 |

**Observed:** the encoder re-emits header fields, opcode bytes, scalar
operands, CALI tokens and tables independently of the original instruction
bytes. Opaque data and ZZ0's fixed unread bytes are retained verbatim.
Tests modify decoded operands and verify that encoding changes accordingly.
The regression pins per-SA counts plus SHA-256 of full CLI disassembly and
text output in `crates/system35-cli/tests/data/sco-hashes.txt`.

**Observed:** MeguLit reader SHA-256
`c18967c709a8614e3c82f5f9be5e18372867d46258dbc1e796b0372b1a65c8f0`
reports 122,314 `walk` text events per SA. All 122,238 retained events match
in content, order and text/choice type. The additional 76 events are entirely
in the following explicit data regions. No native message is omitted.

| Page | Extra events | Evidence for data interpretation |
|---|---:|---|
| 3, SET_MAP | 56 | `#` at `007e` selects table `3a08`; `[3a0c,3b9c)` contains 200 words, read as coordinate pairs by F3. |
| 11, ｽﾀMENU | 9 | Two events are low bytes of table items at `1098/109c`; seven are in `[1239,12d1)`, nineteen four-word F3 records. |
| 17, Sﾊｰﾚﾑ | 1 | `da` at `06d6` is the first byte of an LE32 table item, not text. F1 reads the separately addressed fifty NUL strings. |
| 23, FIGT | 8 | Two 64-byte data blocks contain eight four-word records each; the fake events are coordinate-word low bytes. |
| 197, MMODE | 2 | `be` at `06ae` and `cc` at `06b6` are address-table low bytes. F1/F3 read four separately addressed blocks. |

The 39 short events that previously failed strict Shift_JIS decoding are a
subset of these data events. The larger discrepancy also includes data bytes
that happen to decode successfully. MeguLit's error-resynchronization starts
on these five pages were all inside TABLE/DATA, never inside retained code.
Its `scoLines` groups the raw events into 1,156 lines, compared with 1,152
native-layout static lines. The four additional lines come from SET_MAP;
the other four affected pages keep the same line count, but their last line
has a false data-text suffix. The comparison checks that each genuine last
line is an exact prefix of that raw oracle line. All other grouped lines
match exactly.

Repeat the direct comparison with a local reader; it builds no other project:

```text
node tools/verify-sco.cjs <Japanese-samples> <system35-exe> <alicesoft.cjs>
```

The helper checks the exact native text/kind/offset prefix and the documented
data suffix counts. Every extra oracle event must have an offset inside a
half-open DATA/TABLE range. Offset instrumentation runs only in an in-memory
copy of the supplied reader; its complete event values must match those
from the unchanged reader before comparison. Source anchors are checked.
The helper records extra offsets, data ranges, suffix hashes, line counts,
reader identity and opcode coverage. It does not modify samples or reader
files. CLI disassembly fingerprints changed with the explicit R/V display;
text fingerprints and page/record counts stayed unchanged.

## Storage and allocation

**Derived representation:** each retained `Instruction` is eight bytes: a
u32 source offset and u32 class/choice-state flags. Its end is the next
record's offset, or the source length for the final record. `Page` borrows
the validated source. It stores no per-record raw/unread slice, operand Vec,
or token Vec. `Instructions::get` returns `Result<Option<InstructionModel>>`;
`iter` yields `Result<InstructionModel>`. They reparse one record with the
same command parser used by `decode`, without decoding the page or building
its target marks again. Raw/unread bytes borrow their original source span.
This trades repeated parsing CPU for lower retained memory.

`Instructions::edit(index, closure)` materializes and retains only explicitly
edited models. A repeated edit of one index applies to the stored model.
Edits are kept sorted by index, so each new edit is an ordered insert. Many
edits in descending index order cost quadratic time: 200,000 such edits on a
4 MB page took 45 s, while editing every record of the largest Japanese page
(7,777 records) takes about 33 ms. Iteration does not populate a page-wide
cache. Edited operands remain subject to the
checked encoder's length and decode-equivalence checks. Allocations made
inside a caller's edit closure remain the caller's responsibility.

**Derived bounds:** every record consumes at least one body byte. Record
count and requested growth capacity are bounded by the actual body length,
not a declared record count. Vec growth uses `try_reserve_exact` before
push/extend. Temporary operands and expression tokens are also bounded by
actual source bytes and allocated fallibly. Constant expression folding
uses a fixed 256-value stack. A page with no targets allocates no mark
arrays. On its first target, the decoder fallibly allocates one u8 kind and
one u32 reference-source slot per body byte. EOF is an implicit boundary.
Mark validation walks records and marks in order. Message splitting appends
only new fragments and sorts in place; it does not copy the record array.
Allocation failure returns `AllocationFailed` with the page and offset.

**Measured on Windows x86_64, rustc 1.100.0, release:** each row runs in a
fresh process and measures Windows Job `PeakProcessMemoryUsed` (private
commit, not working set). The input and complete decoded Page stay alive.
Fixtures use a nominal 16,000,000-byte body, including a final `A` and
per-jump self targets; they are not 16 MiB fixtures. The same
measurement helper and exact input bytes are used before and after.

| Shape | Input bytes | Records | Peak bytes, before → after | MiB, before → after | Peak / input, before → after |
|---|---:|---:|---:|---:|---:|
| `R` | 16,000,032 | 16,000,000 | 2,382,585,856 → 213,315,584 | 2272.21 → 203.43 | 148.91× → 13.33× |
| `!80 40 7f` | 16,000,029 | 4,000,000 | 1,209,999,360 → 68,206,592 | 1153.95 → 65.05 | 75.62× → 4.26× |
| `@ u32` | 16,000,028 | 3,200,000 | 999,063,552 → 148,381,696 | 952.78 → 141.51 | 62.44× → 9.27× |

Peak commit includes allocator overhead and simultaneous old/new record
buffers during growth. These figures measure decode only. Iteration adds
one temporary model and its operand/token or table buffers; callers that
collect all models retain those allocations themselves. Encoding also
keeps an output buffer, a second compact decoded Page for validation, and
that decode's temporary marks. The original Page remains live. Encoding
serializes models and reparses the result, then materializes both sides
for comparison; it therefore costs more CPU and memory than decode alone.
Sparse edited models add their owned operand/token storage to these bounds.

**Measured allocation guard:** under a 128 MiB process-commit limit, the old
16,000,000-record `R` case aborts on allocation. The compact decoder returns
a typed `AllocationFailed`; under 256 MiB it decodes all records successfully.
Unit tests also cover count bounds before allocation and capacity-overflow
errors. Other allocation-failure paths have not been exhaustively injected.

## Runtime decoding

`ExecutablePage` validates the shared `Header` and borrows the source bytes.
It decodes only the instruction requested by the VM, through the same opcode,
operand and CALI readers as the static page model. Variable lookup resolves
the operand count of G2+, EE/EG and O/SV at that instruction. The caller
supplies the global choice-open flag, including after a page change.
Unreachable bytes are not interpreted. Every requested span is still bounded
by the actual input length; this does not emulate native invalid pointers.

The runtime reader consumes no operand or encoded suffix for ZZ0. The static
model continues to retain and validate the observed unread `40 7f` bytes for
byte-identical re-encoding. Neither reader evaluates those bytes as CALI.

## Static decoder limits

- Only the pinned Japanese runtime and two scenario archives are covered.
- SCO execution, dynamic H/X output, ZH rendering state, native error effects,
  choice interaction, graphics, sound and saves are not implemented in M1.
- The native `$` open/closed state is global (`0x438394`) across pages.
  Writes at `0x421F5C/0x421FA4` toggle it; page loading does not reset it.
  The linear decoder starts each page closed. M2 must use shared runtime
  state when deciding whether `$` consumes its target.
- Later magic/header variants, later command families, ambiguous dynamic
  layouts (including dynamic G2+), backward
  data tables and externally supplied data extents are not covered.
- Parsing malformed input does not emulate native out-of-bounds access or
  native unchecked CALI stacks. Allocation-failure coverage is limited to
  the guards above; 32-bit targets and native Linux execution are untested.
- Encoding preserves declared file length and instruction boundaries. It
  returns a typed error for stale lengths or a model whose serialized bytes
  decode differently, including embedded delimiters, incomplete expressions
  and unread bytes on other commands. Relocation and automatic length
  recomputation are deferred to M2 or later.
