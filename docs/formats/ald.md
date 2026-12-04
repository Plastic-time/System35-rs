# ALD archives

M0 covers the five Japanese ALD files in [the Kichikuou sample inventory](../games/kichikuou-rance.md).
Evidence labels below distinguish **observed** bytes or instructions,
**derived** relationships checked against those observations, and **inferred**
interpretations that still need other titles or builds.

## Tables and entries

- **Observed (all five JP files):** there is no leading magic. The file starts
  with three-byte little-endian sector pointers. A sector is 256 bytes.
  Pointer 0 locates the link table. Pointer 1 locates the first local header,
  which also ends the link table.
- **Derived (all five JP files, every entry):** pointer index `n` is read at
  file offset `3*n`; its byte offset is `LE24(pointer)*256`.
  Pointer-table storage ends at pointer 0, rather than at a hardcoded size.
  The parser requires both the selected pointer and its following pointer
  to fit there. Trailing table alignment bytes are not entries.
- **Observed (all five JP files):** each complete link-table record has a volume
  byte followed by a little-endian 16-bit local pointer index. Nonzero
  volumes here are 1 and 2. Local indices start at 1. Volume 0 marks a hole;
  the other two bytes of a hole do not select a file.
- **Derived (all five JP files):** a link's zero-based index is its byte position
  relative to the link-table start divided by 3. This is the index printed
  by this CLI and MeguLit. It is independent of the local pointer index.
  GA and GB share the global link map and contribute 1,048 and 174 entries.
  Unused alignment bytes after complete records are ignored.
- **Observed (all five JP files):** each local header has the following fields:

  | Relative offset | Bytes | Field |
  |---:|---:|---|
  | 0 | 4 | Little-endian header size |
  | 4 | 4 | Little-endian data size |
  | 8 | 8 | Little-endian timestamp field |
  | 16 | variable | NUL-terminated raw filename, then header padding |

- **Observed (all five JP files):** all tested headers are 32 bytes. Names include
  ASCII and half-width katakana. The raw name of `ｽﾀｰﾄ.SCO`, for example,
  starts with `bd c0 b0 c4`.
- **Derived (all five JP files, every payload hash):** data starts at
  `header_offset + header_size` and spans the declared data size. Alignment
  bytes after the payload are excluded. The core preserves the filename
  bytes; Shift_JIS conversion belongs to the CLI. `--name` matches strictly
  decoded names uniquely; a decoded collision is an
  error. `--link` selects the zero-based global index, including maps with
  holes. Selection reports the chosen link, while raw bytes remain in the
  core and identify the actual record read.
- **Inferred (timestamp interpretation):** the eight-byte field is Windows
  FILETIME. This agrees with the format reference, but M0 exposes the raw
  integer without calendar conversion.
- **Derived (parser bounds):** tables, names, headers and payloads are bounded
  against the seekable source's actual length before allocating. Names must
  be nonempty and terminate within their header. Headers longer than 32
  bytes are supported by synthetic fixtures; no arbitrary 512-byte header
  cap is imposed. Every range must stay after the tables and before a
  recognized footer, or EOF if none is present.
- **Derived (synthetic read budgets):** local headers are parsed in offset
  order. Repeated headers reuse metadata, and overlapping names share the
  same byte storage. Names are read in chunks of at most 256 bytes, bounded
  by the header's name extent, and only bytes before NUL are retained.
  At most one chunk includes padding. Name segments are scanned once;
  extraction still uses link order.
- **Derived (index storage):** links retain their three-byte representation.
  Local and set ordinals use `u32` indexes. Header metadata is stored once
  per physical header; overlapping names share byte storage.
  `entries()` returns borrowed `Entry` views.
  `entry()` and `write_entry()` accept dense ordinals that exclude holes;
  local ordinals also exclude other volumes. The original global index
  remains available as `entry.link.index`.
- **Derived (complete sets):** `Archive::open(source, slot)` inspects local
  entries and preserves external links. `ArchiveSet::new` requires every
  referenced slot, rejects duplicate slots and differing link maps,
  and exposes entries in global link order. The CLI requires the complete
  set; a lone GA that references GB reports the missing volume.
  A supplied volume that no link references is a typed
  `UnreferencedVolume` error, so a successful set cannot silently ignore
  one of the caller's inputs.
- **Derived (CLI input policy):** the final filename letter is read from
  native encoded path bytes, without requiring a UTF-8 prefix. All supplied
  filenames must share the same prefix before that letter (ASCII case is
  ignored). Mixed game or resource prefixes are rejected with both paths;
  missing, duplicate or conflicting volumes also report input paths.

## Footer and volume identity

- **Observed (all five JP files):** the last 16 bytes start with `4e 4c 01 00`
  (`NL\x01\0`). The little-endian value at +4 is 16. Byte +8 is
  the footer's declared volume. Bytes +9 and +10 match the local entry
  count; byte +11 and the final four bytes are zero in this corpus.
- **Inferred (count width):** the reader exposes +9..+11 as an unsigned
  little-endian 24-bit count. The reference writer packs a count above
  the low volume byte. The observed counts fit in 16 bits.
- **Derived (engine behavior):** the caller supplies a configured volume slot.
  Footer discrepancies are typed diagnostics and never silently change that
  slot. Synthetic fixtures exercise mismatched volume, count and length.
  A recognized footer bounds reads at the final 16 bytes regardless of its
  declared length. Archives without a footer are covered by synthetic tests.

## Original System35 volume selection

**Observed (untouched JP-CD SYSTEM35.EXE):** 274,432 bytes, SHA-256
`ac99fbcd47ae1ad1f8a6d16f55e76d8ca903ecc20f6172ddb7058b3822b01811`.
The embedded banner identifies System3.5 for Windows 1.00, Nov 13 1996.
These addresses belong only to this exact executable. Twenty functions
and 1,367 instruction/data heads were checked against the original file
bytes, with no differences.

| Call chain / address | Observed behavior |
|---|---|
| `0x4134C8(1) -> 0x4133AC` | Creates A-Z path slots per resource class. Registry paths can replace the default prefix + class letter + slot letter + .ALD. |
| `0x410090(type, slot)` | Returns the configured path and rejects slots outside 0..25. |
| `0x4100F5 / 0x41017A` | Loads or consults the class's link buffer. `0x410151` reads the volume byte, `0x410159` the local u16 index, and `0x41015E` subtracts 1 from volume to obtain the slot. |
| `0x4234E3 -> 0x41046E`, then `0x421CE1 -> 0x410210` | The image caller gets a size, then reads data. Both helpers resolve the path with `0x410090` and open it with mmioOpenA. |
| `0x4101B8` | Resolves the selected and following sector pointers. |
| `0x4103CF..0x410430` | Seeks to the entry, reads header size, then reads the sector span minus the header, including alignment padding. |

**Observed (same executable, complete MMIO reference inventory):** the ALD
chains contain no footer magic, volume or count check and no seek-to-end.
The separate seek-to-end path copies saves and uses a different path array.

**Derived:** footer metadata does not identify a volume in this runtime.
The reader preserves the caller's configured slot and reports inconsistent
footer fields as typed diagnostics. It extracts the header's declared
data size; the native padded buffer size is not a payload length.
This is a static conclusion, without a dynamic original-runtime trace.

**Observed (same runtime):** the initial lookup uses the resource class's
last loaded link buffer. After switching files, `0x410397` / `0x4105CD`
reloads the target file's tables and resolves the same global index again.
The new local index is used immediately; its volume does not cause another
switch. A hole on the initial lookup is not searched for in other volumes.
Conflicting records can make the result depend on the prior cached slot.

**Observed (JP-CD):** GA and GB have 2,048 complete link records each and
match byte for byte, with 1,222 non-hole records.

**Derived (reader policy):** ArchiveSet requires identical non-hole maps,
including record positions. Every volume-0 record is a hole regardless of
its other two bytes or its position, including within a table or at its
end. Hole-only tails of different lengths are allowed. A hole versus a
non-hole record is a conflict. This is a safety precondition for a
stateless archive set, not an equality check performed by the native engine.
It preserves the tested original disc's behavior without constructing a
union from inconsistent tables.

## Overlaps and extraction paths

- **Observed (all five JP files):** no payload ranges overlap or share exactly
  the same range.
- **Derived (synthetic fixtures):** each declared payload is read independently.
  Shared and overlapping ranges are supported rather than truncated at the
  following sector pointer.
- **Derived (CLI policy, synthetic fixtures):** extraction preflights every
  selected decoded path before creating files. It rejects traversal,
  absolute paths, invalid Windows components, device names, lossy decoding,
  case aliases and file/directory collisions. Shift_JIS is decoded before
  splitting separators, so a multibyte character whose trail byte is
  `5c` stays intact. Existing targets are never overwritten; existing
  junctions/symlinks below the canonical output root are refused. The
  caller's root and its ancestors may be aliases; absolute and relative
  spellings resolve to the same destination. Concurrent mutation of the destination
  by another process is outside the preflight guarantee.
- **Derived (CLI path policy):** components are limited to 255 UTF-16 units;
  an absolute output path is limited to 32,760 units, leaving room for an
  extended UNC prefix and NUL. Write failures identify the global link,
  entry name, destination and number of completed files. A failed current
  file is removed; previously completed files remain.

## References and limits

**Observed (format cross-check):** MeguLit
`services/original-engines/alicesoft.cjs:listAld` supplies the entry-list
oracle. The [xsys35c manual](https://github.com/kichikuou/xsys35c/blob/master/docs/ald.adoc)
documents multi-volume operation; its
[ALD implementation](https://github.com/kichikuou/xsys35c/blob/master/common/ald.c)
provides a second format reference.

**Inferred / untested:** other ALD signatures (including `20 20 01 00`),
other titles, non-Shift_JIS filenames and undocumented packing variants
are not established by this corpus. M0 does not decompress or interpret
PMS, RIFF or SCO contents, and does not run the game.

**Untested / out of scope:** an unfootered archive whose last 16 bytes happen
to start with `NL\x01\0`, destination changes between preflight and file
creation, and 8.3 short-name aliases.
An undecodable raw name cannot be extracted even with `--link`. Native
reads beyond a shorter volume's link-table region have not been traced;
M2 will check that behavior.
