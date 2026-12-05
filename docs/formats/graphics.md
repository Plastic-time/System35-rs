# Indexed graphics

These notes describe the Japanese System3.5 1.00 executable identified in
[the game inventory](../games/kichikuou-rance.md). Its SHA-256 is
`ac99fbcd47ae1ad1f8a6d16f55e76d8ca903ecc20f6172ddb7058b3822b01811`.
The two tested scenario sets share their graphics archives.
See [PMS images](images.md) for the complete image inventory and decoder.

## Surfaces and drawing

**Observed:** `WW` at `0x4246B0` creates a DIB through `0x418C71`.
The width is rounded upward to a multiple of eight. The DIB is top-down,
with sixteen extra scratch rows. The scenario first requests 1280x400x8,
then 3200x800x8. `WV` selects a viewport through `0x4194FF`. The visible
surface on the tested paths is 640x400. Offscreen text and images are later
copied into that viewport; they cannot be discarded.

| Operation | Observed native path | Indexed implementation |
|---|---|---|
| `G0`, `G1` | `0x41B192` -> `0x42373D` -> `0x41A431`; PMS pixels use `0x413125` / `0x412EE1`. | Load one-based graphics ID, retain indices, apply palette-control bits. `G1` skips pixels equal to its low-byte key. |
| `J0..4` | `0x41CDB5` -> `0x41A250` / `0x41A30C`. | J0/J1 set an absolute/relative position for the next G. J2/J3 set a persistent absolute/relative position. J4 clears the persistent setting. A one-shot setting takes precedence. G0 with ID zero still clears it. |
| `CF` | `0x41C193` -> `0x41888C`, GDI FillRect. | Fill x/y/width/height with an index. |
| `CB` | `0x41C13B` -> `0x4187EA`, four GDI lines. | Draw the inclusive one-pixel rectangle outline. |
| `CC` | `0x41BE30` -> `0x4189E4`, same-DC BitBlt. | Copy source x/y/width/height to destination x/y; retain source pixels across overlap. |
| `CS` | `0x41BE89` -> `0x418A22`. | Indexed copy with a transparent key. Visit rows and columns forward, including for overlap. |
| `CE` | `0x41BF88` -> `0x418B34`, four reveal helpers at `0x4198C0`, `0x41997B`, `0x419A3B`, `0x419B84`. | Produce the completed nonoverlapping copy and return zero to v0. Intermediate reveal timing is incomplete. |
| `EC0` | `0x41C260` -> `0x41888C`. | Fill the viewport with zero. Other E variants are incomplete. |

**Observed missing images:** `0x4234E3` asks for ALD link `ID-1`.
An absent link returns `0xFFFF`; `0x42373D` skips drawing and clears the
one-shot position. The opening requests absent ID 340 with PC=6. The host
preserves this no-op and reports missing IDs. Malformed images and missing
archive volumes are separate errors.

**Observed bounds:** PMS decoding (`0x412EE1`) and CS (`0x418A22`) walk
the DIB linearly with its stride and do not clip, so a row that passes the
right edge continues on the next row. GDI FillRect and BitBlt clip to the
whole DIB, scratch rows included, and `WV` (`0x4194FF`) checks the same
height.

**Derived host boundaries:** image and masked-copy writes keep the native
row wrap. A write that would leave the DIB allocation returns an error
instead of touching other memory. Fills, outlines and opaque copies clip
source and destination together to the DIB. Surface dimensions
are limited to 8192 per side and 16 MiB of indexed storage, including
scratch rows, before allocation. Font surfaces have the narrower documented
3200x800 limit. Unsupported depths, overlapping animated copies and
unsupported command shapes return errors.

## Palettes

**Observed:** `0x416EE6` initializes the 256-entry logical palette. It asks
Windows for reserved entries 0..9 and 246..255. It explicitly sets index 0
to black and 15, 246 and 255 to white. Indices 10..246 have PC_NOCOLLAPSE.
`0x417FBC` translates drawing colour 255 to index 246. The font path retains
GDI's colour translation when palette entries share an RGB value.
The renderer reads the reserved entries from the current display, as the
original does, so those twenty colours can differ between display modes.

**Observed:** `PC` stores its value masked with 7 at `0x4233C4`.
Bit 0 enables pixel loading; bit 1 enables palette loading. PMS palette
loading at `0x4176F7` uses the header's sixteen group bits. It updates only
indices 10..245, skipping G1's transparent key. Bit 2 affects the native
cache path; it has no additional implemented picture effect here.

**Observed:** PF/PW dispatch is `0x41CFCB` (`PF` branch `0x41D0C6`,
`PW` branch `0x41D1FB`). Even selectors fade toward the logical palette;
odd selectors fade toward black for PF or white for PW. Selectors 2/3 also
read the input-break argument. Both arguments are stored as bytes
(`0x41D0CB`, `0x41D16F`), so a duration of 256 behaves like zero.
Return values are written to v0. The no-input completed result is zero.

The shared fade loop is `0x417897`. A nonzero duration has eight steps.
For step s in 1..8, each channel is:

```text
target - trunc_toward_zero((8 - s) * (target - original) / 8)
```

**Observed:** duration zero updates entries 0..254 and leaves 255 alone.
A black/white fade freezes display updates after completion. Image loading
can still update the logical palette. A fade-in exposes it again.

**Derived:** the headless renderer keeps the logical palette, displayed
palette and DIB colour table separately. A G command can update the DIB
table while the displayed palette is frozen. GDI primitives resolve their
colour through the selected palette, then use the first exact RGB match in
the DIB table. Equal RGB entries can therefore share a destination index.
An unimplemented non-exact translation returns an error.
The headless renderer executes completed fade endpoints. `fade_step`
exposes the eight-step arithmetic. The desktop host executes the native
[fade and reveal schedules](time.md), including input-break results,
and uses [window presentation](desktop.md).

## Windows and text

**Observed:** `B1` defines a choice rectangle; `B2` selects it.
`B3` defines a message rectangle; `B4` selects or restores it
(`0x41B8C0`). Coordinates have inclusive right and bottom edges.
`0x42175A` saves pixels when requested, fills unless the keep argument is
set, then draws the frame. Its seven outline distances are 7..1, using
background, foreground, foreground, background, foreground, background,
background (`0x421487`). The original logs a warning and clamps
out-of-range B1..B4 arguments in `0x41B8C0`; the renderer returns an error
for a slot outside 1..100 instead.

**Observed:** `Y1,0` (Y dispatch `0x41E0CC`) clears the selected message
window; a nonzero second argument preserves its interior. R resets to that
window after the bottom edge. The Z commands dispatch at `0x41E55E`.
ZC selectors 1..6 (jump table `0x41E64A`) set message text, choice text,
choice frame, choice background, message frame and message background
colours, stored as words at `0x4358BE`..`0x4358C8`. ZM and ZS select
message and option font sizes. ZC7 sets the independent wait-marker index
through `0x421615`, initially 255. ZE (`0x421F00`) sets the flag at
`0x4383A4` that clears the message window when a menu closes (`0x422061`).
The flag starts at 1, so menus clear the window until `ZE 0`.

**Observed:** choice drawing at `0x422081` uses option height `ZS+4`.
The dynamic bottom is `top + option_count * (ZS+4)`. It saves the previous
pixels and draws labels at the left edge. `0x4223F6` draws two outlines
around the pointer's current option. The renderer accepts an explicit
one-based highlight. Closing a menu restores the saved pixels before the
next instruction or PC checkpoint.

The scanner submits complete text buffers through `Host::text`, including
visible messages and offscreen labels. The terminal's message/draw event
classification is unchanged. Font drawing adds two to the VM's y coordinate,
as `0x424343` does. Each glyph advances a full font cell. The pixel path
converts compact kana and all ASCII bytes through `0x424800` / `0x42482B`;
ASCII becomes a fullwidth space. See [font selection](vm.md#font-selection).

## Covered output and limits

**pass:** both Japanese sets decode all 1222 images. Their title, first
three dialogue buffers, first menu and first map after ending a turn match
the original at all twelve checkpoints, including every palette index.
The [game inventory](../games/kichikuou-rance.md#headless-graphics) records
hashes and the caller's environment answers.

**Incomplete:** other paths; CL/CM/CP/CD and nonzero EC/ES/EE/EG; custom
bitmap glyph banks other than A's built-in marker; other depths;
non-exact GDI colour translation; writes outside the DIB allocation;
and other runtime builds. The desktop A wait reads its marker from the
player's matching runtime, draws raw indices, waits for input and clears
the message window. Headless A retains its immediate clear and stub count.
The VM's conservative input/timer counters still retain their original
stub counts even in the live host; those counts alone do not identify a
missing desktop effect. Audio and settings remain incomplete. A matching
checkpoint does not establish a complete playable engine.
