# 鬼畜王ランス (Kichikuou Rance)

M0 and M1 target the original Japanese release and its bundled scenario update.
The M2 text subset is tested on both scenario sets.
The repository contains engine code, synthetic fixtures, counts and hashes.

## Builds

| ID | Runtime / scenario set | Evidence and limits |
|---|---|---|
| JP-CD | Japanese distribution disc, System3.5 1.00 | ISO volume date 1998-11-09. The runtime banner says Nov 13 1996. This does not establish a 1996 first-press disc. |
| JP-update | The same disc's bundled scenario update | A separate SA from the bundled LZH. Stored timestamp: 1996-11-14 01:24:14. |

JP-CD's scenario archive has an ISO stored timestamp of
1996-11-14 07:04:34. Both SAs contain 201 S350 pages.
MeguLit's linear walker reports 122,314 text events per SA, including
679,694 hiragana and 164,418 katakana characters. Strict Shift_JIS decoding
has 39 exceptional short events in two pages containing binary-style data;
the other 199 pages have none. This identifies the scenario as Japanese
without treating every walker event as plain text.

JP-update changes link 50 (`Cﾊｰﾚﾑ.SCO`) from 3,349 to 3,354 bytes.
The other 200 payload hashes match JP-CD.

## Archive inventory

| Build | Archive | Bytes | Entries | Entry magic | SHA-256 |
|---|---|---:|---:|---|---|
| JP-CD | 鬼畜王GA.ALD | 29054224 | 1048 | 504d0100 (PMS) | `5ae182d7a79be5818d0df3cecf269e68a1d951fdc1c195c8f8240aa2f394eeb7` |
| JP-CD | 鬼畜王GB.ALD | 19082256 | 174 | 504d0100 (PMS) | `5e829bee326c679995108db8fe1be5d517062e47a93b30d02772fc28bd4d3adb` |
| JP-CD | 鬼畜王SA.ALD | 3274000 | 201 | 53333530 (S350) | `2fda9060fa41095086025009357c0df0c47674a5af8557acdc5ccfc88a059328` |
| JP-CD | 鬼畜王WA.ALD | 2150928 | 51 | 52494646 (RIFF) | `159612c81aa858fcd54a20215e6771bc55901b7c298a4302b4fd65398b810ce1` |
| JP-update | 鬼畜王SA.ALD | 3274000 | 201 | 53333530 (S350) | `6803ff7b17b1a06850f33f8ee5eff7b3b6f774fcd18293b6f3308addc4a668b7` |

These counts refer to physical entries local to each volume. Native runtime
evidence is documented in [ald.md](../formats/ald.md).
JP-update's archive comes from the update LZH bundled with the disc.

## Runtime identity

The untouched JP-CD `SYSTEM35.EXE` is 274,432 bytes. Its SHA-256 is
`ac99fbcd47ae1ad1f8a6d16f55e76d8ca903ecc20f6172ddb7058b3822b01811`.
The embedded banner says System3.5 for Windows 1.00, Nov 13 1996.
Static analysis confirms that link records select configured file slots;
footer metadata does not select a volume. See [the instruction chain](../formats/ald.md#original-system35-volume-selection).

## Validation

- **pass:** five archive identities and 1,675 entry metadata records and
  payload hashes match the registered regression fingerprints.
- **pass:** MeguLit directly reads all five files. CLI listing and extraction
  match every entry and payload across four complete sets.
- **pass:** synthetic fixtures cover missing and conflicting volumes, holes,
  high index bytes, malformed tables/headers/names/ranges, optional footers,
  footer diagnostics, shared or overlapping payloads and extraction paths.
- **pass:** JP-CD and JP-update each decode and re-encode all 201 SCO pages
  byte-identically. Both have 32-byte `S350` headers.
- **pass:** JP-CD has 413,411 disassembly records and 291,121 commands;
  JP-update has 413,412 and 291,122. Each has 122,273 message fragments,
  122,238 coalesced static text events, six address tables and eleven data blocks.
- **pass:** all 122,238 native-layout text/choice events per SA match the
  MeguLit sequence. Its 76 additional events are in explicit data regions.
  Its `scoLines` output has four additional lines and four final lines with
  data-text suffixes. See [SCO evidence](../formats/sco.md#regression-and-external-comparison).

Set `SYSTEM35_SAMPLES` to the Japanese sample root, including both JP-CD
and JP-update. The real-game regression prints a skip message when unset.
The checked-in manifest stores only SHA-256 values and entry counts.

An optional manifest can be supplied with `SYSTEM35_EXTRA_MANIFEST`, or
placed in the gitignored `/local/ald-hashes.txt`. Only the default path is
optional: its absence prints a skip message. An explicitly configured path
must be readable, including when the sample root is unset. Each row has archive SHA-256, entry count, metadata/payload
fingerprint, and an optional diagnostic SHA-256. An omitted diagnostic
fingerprint means no diagnostics. Extra inventory is not part of this
release's compatibility claim.
Every registered archive hash must appear in the selected sample tree,
including hashes from an optional manifest. The regression constructs each
directory's G/S/W volume sets and checks totals of 1,222 / 201 / 51 entries.

To repeat the external comparison without building another project:

```text
node tools/verify-ald.cjs <Japanese-samples> <system35-exe> <alicesoft.cjs>
```

The helper uses a fresh temporary extraction tree and removes it on exit.

The SCO regression uses `tests/data/sco-hashes.txt` in the CLI crate. It
checks each page's byte-identical roundtrip, per-SA counts and full CLI
disassembly/text SHA-256. An optional additional manifest uses
`SYSTEM35_EXTRA_SCO_MANIFEST` or the gitignored `/local/sco-hashes.txt`;
an explicitly supplied path must be readable even when samples are unset.
The public compatibility claim remains the two Japanese sets above.

```text
node tools/verify-sco.cjs <Japanese-samples> <system35-exe> <alicesoft.cjs>
```

The comparison uses the supplied reader directly. It reports all documented
data-region differences, raw line-grouping differences and opcode counts.

## Text execution

The caller supplies
[`kichikuou-input.txt`](../../crates/system35-cli/tests/data/kichikuou-input.txt)
with `--input`. The title SCO SHA-256 is
`f91b0434e095d97b0f6408adb90ad620d810658699752bbda471e9bb92b349f1`.
Its hitbox table at `0x1235` defines rectangle 6 for a fresh game, centered
at (347,331). IM at link 11 `0x2DC`, `0x2F5`, `0x3B9` receives
release/left/release. The same entries work on a second title visit.

The map SCO SHA-256 is
`b0703c9d437c8221f015ea1c2ea54d9c85b87120789b50815c012865aad681ff`.
IM at link 13 `0x359`, `0x370`, `0xB26` and link 9 `0x60` receives
release; link 13 `0x13F` receives right-click. This opens the scenario's
numbered menu. The fixture does not choose a menu option. Other pointer
screens require their own caller-supplied entries.

Both scenario sets have the following results with seed 1, clock baseline 0
and the fresh-install text host. The first choice is link 13, offset `0x450`.
Default execution stops there on stdin EOF. `--choices 5` advances one turn
and stops at the next menu when the answer sequence ends.

| Set | Path | Messages | Option labels | Instructions | Command calls / kinds | Stub calls / kinds |
|---|---|---:|---:|---:|---:|---:|
| JP-CD | First menu | 221 | 5 | 57,435 | 57,138 / 60 | 7,072 / 38 |
| JP-update | First menu | 221 | 5 | 57,435 | 57,138 / 60 | 7,072 / 38 |
| JP-CD | `--choices 5` | 235 | 10 | 58,619 | 58,292 / 60 | 7,221 / 38 |
| JP-update | `--choices 5` | 235 | 10 | 58,619 | 58,292 / 60 | 7,221 / 38 |

Each path has 63 offscreen draws. Option labels do not count against
`--max-lines`. Stdout includes messages and numbered option labels, all
terminated by LF. Its SHA-256 is identical across the two sets:

| Path | Stdout lines | SHA-256 |
|---|---:|---|
| First menu | 226 | `1e58c1ab9658535e1616db642cad212f1f64bd1698da6db9b90b295ccc710f45` |
| `--choices 5` | 245 | `2ef02ebb282778cd2eaa13c71edc8b3a5d82d33056f66b53ae8fbc98f954c39c` |

Both paths trace the same 63 off-screen draw records, including the
benchmark labels. Their `draw` trace lines, each ending in LF, hash to
`9e54c349b27f824f38704730cf2d97a40e080523b761767ed847746402efd6b8`.

**pass:** the original runtime was run from fresh copies of the original
files on an isolated Windows desktop. In each set, the default path matches
221/221 visible raw message buffers and 5/5 option buffers. The fixed path
matches 235/235 messages and 10/10 option buffers. The original's actual
startup seed and timer baseline were recorded and supplied to each VM run.
Input was supplied through a process-local adapter; native clocks were
not replaced. This checks message bytes and order, not engine pixel output.

M1 checks all 297/327 executed literal events on the two paths, including
offscreen text and option text. Of the visible buffers, 215/223 directly
match literal source text; 6/12 include H/X insertions and match complete
native buffers. All 63 draw buffers also match, including the performance
labels. The fixture supplies explicit timer answers of 1 at link 6
`0xA5` / `0x149`, the original's measured graphics/CPU values. Ordinary
timer reads retain the virtual clock formulas.

QD creates a run-local save slot. LP now finds it and the scenario executes
two QP calls per turn-save pass at link 33 `0xA00` / `0xA09`. The default
path executes two QP calls; `--choices 5` executes four. These update
saved data without adding text, so the stdout hashes above are unchanged.
The VM's v671/v672 are 1/1, and link 1's two threshold checks keep v225=2.

A run with the text observer disabled reaches the same first menu. Its
640x400 capture is pixel-identical to the observed run. Six seed sequences
also match the native RNG's result and state for all 42 calls, including
zero, signed high-bit seeds and a 65535 upper bound. See
[VM semantics and substitutions](../formats/vm.md).

## Headless graphics

**pass:** GA contains 1048 and GB contains 174 eight-bit PMS images.
All 1222 decode; failures are zero. The direct native decoder comparison
covers 120,835,296 pixels. See [the inventory](../formats/images.md).

The renderer preserves a 3200x800 indexed canvas and produces the 640x400
viewport. Windows GDI uses the MS PGothic face selected by the original's
font mapper. The twelve checkpoints below have zero differing RGB pixels
and zero differing palette indices against the original's captured window
and indexed surface. No images or font files are stored here.

| Set | Seed | Clock baseline | Graphics/CPU answers |
|---|---:|---:|---:|
| JP-CD | 42869281 | 42869265 | 6 / 6 |
| JP-update | 43121843 | 43121828 | 1 / 1 |

The answers are environmental measurements. The complete native decimal
benchmark labels establish these returned values; raw elapsed timing was
not separately captured. JP-CD's additional frame observation changes its
graphics benchmark label relative to the control run. Its visible story
messages remain identical. Pixel comparisons use the captured run's answers,
without changing the checked-in M2 fixture's 1/1 defaults.

| Checkpoint | Command checkpoint | Indexed SHA-256 |
|---|---|---|
| JP-CD title | `title` | `f983e88d4b4b1b2c1306077e25ee12b34c053a09bbd7bfeaa3ba1eb68ef65de7` |
| JP-update title | `title` | `9a27e25413485ff062a6dd74f2eec4e654b98d1021a850e87dbf02b713083935` |
| First dialogue, both sets | `message:1` | `0fe20c9e81799b6cc6987c3f3f595c0527d3ff2aca74846fa3f5fb07c766d674` |
| Second dialogue, both sets | `message:2` | `f37a81150966bbfd9931f00b3782dd47645e6e1f51589760e05ca4bdcccd9e5c` |
| Third dialogue, both sets | `message:3` | `dfac991c5044dd9b18cae8fdd8d3ab7c0c754954ddae2b3382df6c6cb4e09be3` |
| First menu, both sets | `choice:1 --highlight 5` | `43e1cdca128de2d469349323996a6da698733823e7a8d71ebbd0625bc99d1257` |
| Map after ending a turn, both sets | `--choices 5 --at pc:13:0x145:2` | `1936ee4bdd0298d9333cfdffbc837d5ee557d795b6613d909b8510eb8f7f4491` |

The sample-gated render regression checks both indexed and RGBA hashes in
`tests/data/render-hashes.txt`. It uses Windows GDI; a missing Japanese font
is reported explicitly. The equivalent font and frame tests print a skip
message where that rasterizer or the selected face is unavailable.
This compares stable frames, not intermediate reveal frames, input latency
or a complete playthrough. See [graphics limits](../formats/graphics.md).

## Desktop drawing

Windows `play` runs the title and strategy-map input through local window
messages. Both Japanese sets were driven through title click, right-click
map menu and the fifth menu option to a frame after one turn. Controlled
captures use seed/clock identities from the native runs and two benchmark
timer answers of 1. Coordinates and buttons come from mouse messages.
At six checkpoints per set, the original window, presented window and
headless render agree in RGB and in the retained palette indices.

Live input can revisit a pointer instruction many times. The desktop
map checkpoint is `pc:13:0x137:2`, before the input loop; the fixed-input
headless route can still use `pc:13:0x145:2`. Both show the same completed
map. The first natural prologue fade has nine submissions, including the
repeated last palette. Its first CE4 has 641 partial/full submissions.
Those sequences match the native RGB frames. Timing granularity and
scheduling differences are recorded independently of pixel agreement.

With a real clock and no timer overrides, startup benchmark numbers can
differ. In a measured run, the unhovered title differed from the timer-1
reference only in its two numeric fields. Other title pixels agreed.
The no-input-file mouse route continued to the same map frame. These
measurements are environment-dependent, not fixed defaults or a claim
of equivalent benchmark execution cost.

See [window/input semantics](../formats/desktop.md) and
[drawing/wait timing](../formats/time.md) and
[application menus](../formats/desktop.md#application-menus).

## Audio

Both Japanese sets share 51 PCM effects: 48 mono 22050-Hz 8-bit files and
three mono 22050-Hz 16-bit files. All 51 decode, with zero failures and
2,139,018 PCM bytes. SHA-256 over each one-based link as LE32 followed by
its PCM is `c04d824ebba0faf9269874996d21bc173a40359267f5d73c5a5219e258d443e8`.

The silent original-runtime span through the first turn contains 18 sound
commands: one MV, nine SP and eight SS. Its nine waveOutWrite payloads
total 615,684 bytes. Decoded effect buffers match each payload byte for
byte. The four changed nonzero music requests select physical CD tracks
28, 3, 2 and 2. The two sets have the same command and PCM sequences.
The disc reader finds the distribution's CUE and all 28 audio tracks.

The headless audio regression pins 32 events, including virtual completion
notifications, with SHA-256
`820d0535c074884dfcaf8ff37393c027e41463dd59f33c1562b6d4fb5d159238`.
Effect completion is timestamped when the queued message is dispatched.
This is a deterministic VM clock fingerprint, not an endpoint recording
or a claim that independent real-time runs have equal timestamps.
See [audio sources, commands and output](../formats/audio.md).

## Disc startup

The MODE1/2352 data-track reader exposes the nine `GAMEDATA` files without
extracting them. Every file matches the loose control by size, bytes and
SHA-256. The primary tree stores Shift-JIS names; the preferred Joliet tree
stores UCS-2 names. See [disc data files](../formats/iso9660.md).

For each Japanese set, replaying the same recorded clock and input through
the first turn produces identical results from the disc and loose sources:
4,458 raw frame records, the audio trace, VM dispatch and completion records,
and effect and music PCM. The disc set executes 58,751 VM events; the update
set executes 58,811. This compares file sources under the same host services,
separately from the original-window comparisons above.

Zero-argument Windows starts from both layouts reach the map. The disc
layout needs only the CUE, image and engine executable; the updated layout
adds the official scenario replacement. Each live capture submits the same
nine effect buffers as the original: 615,684 bytes, concatenation SHA-256
`b3cf5f57074221eb6ba9ce550ae2e7f492dd9f746597099765fad8e1e5481775`.
Independent live launches do not promise equal wall-clock timestamps or
queued mixed PCM.

## Not tested

- Scenario paths beyond the two documented menus; executing the changed
  JP-update page 50; other graphical pointer screens; rendering outside
  the twelve headless checkpoints,
  endpoint audio and a playthrough. M5 save/menu coverage is described in
  [ASD saves and settings](../formats/asd.md); it does not cover all game saves.
- Other native runtime builds, titles, footer signatures or packing variants.
- Other image formats/depths and SCO command effects outside the documented
  VM subset. M1 decoding alone does not establish execution behavior.
- Native Linux execution, Unix symlink behavior, resource-exhaustion failure
  injection, whole-extraction rollback, and archives larger than 4 GiB.
- Concurrent destination changes, 8.3 aliases, and footer-shaped bytes at the
  end of an archive that does not actually have a footer.
- Other retail disc pressings. The tested disc has 1998 volume metadata.
