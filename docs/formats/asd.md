# ASD saves and persistent settings

These notes cover the Japanese System 3.5 1.00 runtime, SHA-256
`ac99fbcd47ae1ad1f8a6d16f55e76d8ca903ecc20f6172ddb7058b3822b01811`.
Addresses refer to that executable. Other save versions are unsupported.

## Commands and filenames

| Status | Command | Native entry | Result in v0 |
|---|---|---|---|
| Observed | `QD E`: full save | `0x423080` | 1 on success, 255 on failed open |
| Observed | `LD E`: full load | `0x422DC6` | 0 on success, 255 on failure |
| Observed | `QP E R E`: partial write | `0x4231C3` | 1 / 255 |
| Observed | `LP E R E`: partial read | `0x422ECF` | 0 / 255 |
| Observed | `QC E E`: copy second slot into first | `0x423261` | 1 / 255 |
| Observed | `QT E R`, `LT E R`: local modification time | `0x422F6D` | 0 / 255; six zero words on failure |
| Observed | `QB E E R E`: consume operands without file access | `0x423353` | Preserved |

**Observed:** `0x422D00` reads an unsigned word. Numbers 0 and 1 select
A; numbers 26 and above select Z. The remaining numbers select B through Y.
`0x4133AC` builds 26 paths. In the normal ALD layout these are the scenario
prefix followed by `S`, `A` through `Z`, and `.asd`. The filename of the
scenario volume `exampleSA.ALD` therefore gives `exampleSA.ASD` for slot A.
Filename matching is case insensitive. Registry path overrides and the
legacy `SLEEP.asd` layout are outside the supported normal start.

**Derived writable layout:** `play` writes loose-layout saves beside the
game's ALD files. A disc source writes them in `savedata` beside its CUE.
`--save-dir <directory>` overrides this location. The ASD names and contents
are unchanged, so files can be copied between the original and this player.
The image and original archives are never written. Failed persistence
returns v0=255, prints one notice per kind of failure and leaves the game
running. `run` and
`render` use a private in-memory store for the current run.

## Version 2 layout

**Observed:** all integers are little endian. The full-save header is 256
bytes. There is no checksum, compression or encryption. The native check
at `0x422D90` tests the version at offset 92, without checking the signature
or title. The Rust reader additionally bounds and validates every block.

| Offset | Bytes | Meaning |
|---:|---:|---|
| 0 | 92 | Native System 3.5 save signature and zero padding |
| 92 | 4 | Version 2 |
| 96 | 32 | Raw title bytes, including the MT suffix, truncated to 32 bytes |
| 128 | 4 | One-based internal page number |
| 132 | 4 | PC relative to the SCO payload base, after QD operands |
| 136 | 8 | Zero |
| 144, 148 | 4 each | Variable block offset and raw-data length |
| 152, 156 | 4 each | String block offset and raw-data length |
| 160, 164 | 4 each | Array block offset and total block length |
| 168, 172 | 4 each | Stack block offset and total block length |
| 176 | 80 | Zero |

**Observed variables:** writer `0x41A5C3`, reader `0x41A570`. A 16-byte
block header contains 8192 followed by 12 zero bytes. The following 19,636
bytes cover `0x4318B8..0x43656C`. The length in the outer header excludes
the block's 16-byte header. The first 16,384 bytes are 8192 scalar words.
The remaining 3,252 bytes contain:

- Ten words: choice size, message size, ZC0 palette bank, ZC1 message color,
  ZC2 choice color, ZC3 choice border, ZC4 choice background, ZC5 message
  border, ZC6 message background, and a reserved word.
- Two 101-entry window tables, starting at `0x4358CC` and `0x435F1C`.
  Each 16-byte entry holds inclusive left/top/right/bottom words, a save
  flag word and six reserved bytes. Normal B commands address 100 entries;
  the extra physical entry is still serialized.

**Observed strings:** writer `0x41DE18`, reader `0x41DEC1`. The 16-byte
header contains count 5000, width 50 and eight zero bytes. The outer length
is 250,000, excluding that header. Each slot preserves all 50 raw bytes,
including bytes after the first NUL. A shorter MS/MM assignment does not
clear an old string's tail.

**Observed arrays:** writer `0x423DED`, reader `0x423FEA`. The 16-byte
header contains total word count, array count and eight zero bytes. Each
16-byte directory entry contains slot, word count, absolute file offset
and a reserved zero dword. Data follows in slot order. Only DC3-marked
arrays are saved. DC allocates N+2 words; only N words are serialized.
LD copies data into the existing live allocations. It does not create
arrays or restore alias descriptors.

**Observed stack:** writer `0x4202A6`, reader `0x420369`. A 16-byte header
contains length 10 and 12 zero bytes, followed by five state words.
A second 16-byte header contains the used stack length and 12 zero bytes,
followed by the stack bytes. The outer length is `42 + used length`.
The state words are total page calls, total local calls, a reserved word,
local calls in the current page, and saved words in the current local call.

| Frame | Encoded bytes |
|---|---|
| Page call, 13 bytes | Saved-word count u16, local depth u16, internal return page u32, return PC u32, tag FF |
| Local call, 7 bytes | Saved-word count u16, return PC u32, tag EE |
| Saved words, 2N+5 bytes | N words, original base u16, N u16, tag DD |

**Derived validation:** the reader checks dimensions, offsets, lengths,
overlaps, array slots/counts, frame tags and stack counters before applying
the load. Malformed input returns a typed error. A failed load leaves VM
state unchanged. The implementation does not reproduce unchecked native
memory reads. File size is capped at 35 MiB; the native stack limit is 8192
bytes. Unknown signature/header bytes and an old file tail are accepted.

## State boundaries and quirks

**Observed:** QD snapshots v0 before assigning 1. LD assigns v0=0 after
restoration. A load restores PC, scalars, the serialized graphics tables,
strings, marked-array contents and the mixed call/word stack. Canvas
pixels, palettes, RNG, sound, active window rectangles, border switches,
wait color and live alias descriptors are absent. The scenario redraws
after loading; this format is not a snapshot of the whole process.

**Derived:** the player renders text with GDI at heights 1 to 255, the
range its ZM and ZS accept. LD refuses a save whose text or choice size
is outside that range: v0=255 and nothing is restored. It also refuses a
saved PC or call-stack return address whose page is not a scenario ALD link
or whose offset lies past that page, instead of stopping at the next step.
A string slot without NUL is refused too: string commands never overrun a
slot here, so only a damaged file can contain one.

**Observed:** QD first uses `_lopen(WRITE)` and falls back to `_lcreat`.
Nonempty writes preserve an older, larger file's tail. `_hwrite(..., 0)`
instead truncates at its seek point. An empty saved array or the final
empty stack therefore removes the old tail. QC replaces the destination.
These behaviors are retained.

**Observed:** scalar LP/QP helpers (`0x41A65B`, `0x41A6DD`) use word
offsets/counts. Array helpers (`0x4241ED`, `0x424157`) seek by the live
element index in bytes and transfer N bytes, while the live memory address
uses word units. A missing saved array leaves data unchanged and still
returns success. A zero-length QP truncates at its seek point. These unit
and truncation quirks are retained; native out-of-bank accesses are refused.

**Observed:** LP/QP read only the header fields they seek through: the
variable block offset at 144, or the array block at 160 and its table.
They do not check the version or the other blocks. LP copies the bytes
still present when the file is shorter than the requested span, and QP
writes its bytes in place. After a truncating QP, partial reads before
the truncation point therefore still succeed.

## Settings file

**Observed:** native global settings use
`HKCU\Software\AliceSoft\System35` (`0x413225`); per-game fields use
`HKCU\Software\AliceSoft\Game0` (`0x4134C8`). Native reads also call
RegCreateKeyExA. The player reads or writes neither registry key.

**Derived mapping:** `system35.settings` is UTF-8 plain text in the same
writable directory as the ASD files, with one `key=value` per line.
Like separate registry values, each field stands alone: a missing, unknown
or invalid field takes its default, spaces and a byte order mark are
ignored, and a later line wins. A file that cannot be read at all (over
4 KiB, not UTF-8) is reported once and left unchanged for the session. Settings are saved after each window-mode
change and on exit. Native code writes when the old window is destroyed,
so its registry briefly holds the previous mode; the value after a normal
exit is the same.

| File key | Native value | Default |
|---|---|---|
| Version | バージョン, REG_SZ | 1.00 |
| FontName | ﾌｫﾝﾄ名, REG_SZ | Empty: device default, mapped to MS PGothic. A face no longer installed falls back to it with a notice; the saved name is kept |
| FullScreen | ﾌﾙｽｸﾘｰﾝ, REG_DWORD | 0 |
| AutoCursorEnable | 自動ｶｰｿﾙ移動, REG_DWORD | 1 |
| AutoCursorCount | 自動ｶｰｿﾙｶｳﾝﾄ, REG_DWORD | 8 |
| FullScreenSize | ﾌﾙｽｸﾘｰﾝｻｲｽﾞ, two binary dwords | 640,480 |
| WindowType | ｳｨﾝﾄﾞｳﾀｲﾌﾟ, REG_DWORD | 1: resizable; 2: fixed |

**Derived safety boundary:** fullscreen creates only application-owned
windows. It does not change the display mode, system palette, cursor clip
or desktop settings. Native registry path overrides, palette-device mode
and debug dialogs are not enabled by a normal start.

## Comparison coverage

**Observed:** a native first-turn save has 318,466 bytes: block offsets
256 / 19,908 / 269,924 / 318,404; outer lengths 19,636 / 250,000 / 48,480 /
62. Arrays 1/2/4/10 hold 20,000/1,800/2,100/300 words. Its 20-byte stack
has state words 1/1/0/0/0. Re-encoding the entire file is byte identical.

**Observed comparison:** the real game menu copies A to B and then changes
v22 to 2 with QP. Executing the recorded input/clock span in the Rust VM
produces both native files byte for byte. Original-to-Rust and
Rust-to-original LD continuations agree at the load boundary and the next
128 native command boundaries: PC, scalars, graphics, strings, arrays and
stack. These are controlled same-clock comparisons, not independent
real-time launches or a full-playthrough result.

Other runtime builds, custom string dimensions, registry save overrides,
concurrent writers and full-game save coverage remain untested.
