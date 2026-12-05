# Indexed PMS images

This page covers the Japanese runtime with SHA-256
`ac99fbcd47ae1ad1f8a6d16f55e76d8ca903ecc20f6172ddb7058b3822b01811`.
JP-CD and JP-update share the same GA and GB graphics archives.
Addresses below refer to that executable.

## Inventory

**Observed:** every graphics entry begins with `50 4d 01 00`. All 1,222
entries have a 48-byte header, eight-bit indices, a 768-byte RGB palette at
offset 48, and a compressed pixel stream at offset 816. Every stream ends
exactly at the end of its ALD payload. There are no alpha streams in these
entries. Uninterpreted header fields are zero.

| Archive | Entries | Decoded | Failed | Dimensions | Decoded pixels | Palette masks |
|---|---:|---:|---:|---|---:|---|
| GA | 1,048 | 1,048 | 0 | 25 sizes, 24x19 through 640x400 | 86,991,848 | `ffff`: 1,046; `0000`: 2 |
| GB | 174 | 174 | 0 | 104x59, 192x256, 640x294, 640x400 | 33,843,448 | `ffff`: 174 |

The two zero-mask images are links 396 (640x400 at 0,0) and 815 (640x106
at 0,294). Their pixels still decode; loading their palette changes no group.

**Observed:** the installed runtime data directory contains no loose image
files. The disc's supplementary directories contain ten uncompressed BMPs:
five eight-bit and five 24-bit images. Neither 201-page scenario contains
a literal `.bmp`, `.pms`, `.vsp`, `.qnt`, `.png`, `.jpg` or `.jpeg` filename.
The surveyed scenario image path uses numeric G links; the supplementary
BMPs are outside this decoding claim. This scan does not establish arbitrary
computed filename behavior.

### Complete graphics link inventory

The table lists every entry once. Consecutive identifiers are compressed
into inclusive ranges. Identifiers are one-based global graphics links;
GA and GB occupy different slots in the same link table. Every row has the
signature, bit depth and palette layout stated above.

| Archive | Links | Count | Width x height | Origin | Palette mask |
|---|---|---:|---|---|---|
| GA | 820-831 | 12 | 24x19 | (0,0) | `ffff` |
| GA | 814 | 1 | 32x32 | (0,0) | `ffff` |
| GA | 842 | 1 | 120x55 | (0,0) | `ffff` |
| GA | 841 | 1 | 160x20 | (0,0) | `ffff` |
| GA | 843 | 1 | 168x155 | (0,0) | `ffff` |
| GA | 1-100, 246-250, 252-263, 350-360, 365-374, 379-388, 390-392, 395, 397, 401-499 | 252 | 192x256 | (0,0) | `ffff` |
| GA | 836 | 1 | 200x98 | (0,0) | `ffff` |
| GA | 861 | 1 | 224x100 | (208,186) | `ffff` |
| GA | 894 | 1 | 256x202 | (192,194) | `ffff` |
| GA | 895-896 | 2 | 264x202 | (160,194) | `ffff` |
| GA | 897-898 | 2 | 264x202 | (216,194) | `ffff` |
| GA | 364, 378, 1001-1064 | 66 | 288x192 | (0,0) | `ffff` |
| GA | 600-612 | 13 | 304x186 | (8,11) | `ffff` |
| GA | 613-654, 692, 695-800 | 149 | 304x196 | (8,6) | `ffff` |
| GA | 891 | 1 | 320x144 | (0,256) | `ffff` |
| GA | 892 | 1 | 320x144 | (320,256) | `ffff` |
| GA | 889, 1100-1130, 1158-1161, 1164, 1167-1185, 1191-1193, 1209-1211, 1235-1248, 1255, 1267, 1270, 1273, 1288-1296, 1298-1299, 1316-1321, 1335-1336, 1338-1339, 1347-1358, 1361, 1364, 1367, 1370, 1373, 1376, 1379, 1386-1387, 1392-1394, 1397-1398, 1400-1405, 1413, 1443, 1450-1455, 1457-1458, 1478-1479, 1505-1507, 1509-1519, 1522-1523, 1526, 1528 | 163 | 320x256 | (0,0) | `ffff` |
| GA | 890, 1131-1136, 1138-1157, 1162-1163, 1165-1166, 1186-1190, 1194-1208, 1212-1221, 1223-1234, 1249-1251, 1253-1254, 1256-1266, 1268-1269, 1271-1272, 1274-1287, 1297, 1300-1315, 1322-1334, 1337, 1340-1346, 1359-1360, 1362-1363, 1365-1366, 1368-1369, 1371-1372, 1374-1375, 1377-1378, 1380-1385, 1388-1391, 1395-1396, 1399, 1406-1412, 1414-1442, 1444-1449, 1463-1476, 1480-1504 | 253 | 320x256 | (320,0) | `ffff` |
| GA | 809 | 1 | 384x126 | (128,271) | `ffff` |
| GA | 887 | 1 | 384x288 | (128,64) | `ffff` |
| GA | 810-811 | 2 | 408x122 | (32,259) | `ffff` |
| GA | 807-808 | 2 | 408x122 | (200,3) | `ffff` |
| GA | 888 | 1 | 472x145 | (0,112) | `ffff` |
| GA | 815 | 1 | 640x106 | (0,294) | `0000` |
| GA | 906-919, 1137, 1222, 1252, 1520-1521, 1524-1525, 1527, 1529-1530 | 24 | 640x256 | (0,0) | `ffff` |
| GA | 900-905 | 6 | 640x257 | (0,0) | `ffff` |
| GA | 1700 | 1 | 640x266 | (0,0) | `ffff` |
| GA | 103-105, 122, 149, 156, 163, 171, 209-210, 237, 251, 389, 500-502, 516, 806, 862 | 19 | 640x294 | (0,0) | `ffff` |
| GA | 396 | 1 | 640x400 | (0,0) | `0000` |
| GA | 270-283, 304, 693-694, 801-805, 812, 817-819, 870, 893, 899, 1701-1720, 1730-1748 | 68 | 640x400 | (0,0) | `ffff` |
| GB | 849 | 1 | 104x59 | (0,0) | `ffff` |
| GB | 394 | 1 | 192x256 | (0,0) | `ffff` |
| GB | 101-102, 106-121, 123-148, 150-155, 157-162, 164-170, 172-193, 195-208, 211-236, 238-240, 299-300, 361-363, 375-377, 393, 503-515, 517 | 151 | 640x294 | (0,0) | `ffff` |
| GB | 298, 301-303, 837-840, 844-848, 850-857 | 21 | 640x400 | (0,0) | `ffff` |

## Header

**Observed:** `0x41A318..0x41A332` identifies the two-byte `PM` prefix
and selects image type 2. The geometry loads at `0x41A3B0..0x41A3C8`
copy four 32-bit fields without scaling. The eight-bit depth check is at
`0x412EF0..0x412EF5`; the stream pointer load is at `0x412F21..0x412F26`.
The palette pointer and mask loads are at `0x417748..0x41774F`.

| Offset | Bytes | Meaning in the supported files |
|---:|---:|---|
| `00` | 2 | `PM` signature |
| `02` | 2 | Version field, always 1 |
| `04` | 2 | Header length field, always 48 |
| `06` | 1 | Pixel depth, always 8 |
| `07` | 3 | Uninterpreted, always zero |
| `0a` | 2 | Palette group mask, little-endian |
| `0c` | 4 | Uninterpreted, always zero |
| `10` | 4 | Signed x origin, little-endian |
| `14` | 4 | Signed y origin, little-endian |
| `18` | 4 | Width, little-endian |
| `1c` | 4 | Height, little-endian |
| `20` | 4 | Pixel stream offset from the start of the image |
| `24` | 4 | RGB palette offset from the start of the image |
| `28` | 8 | Uninterpreted, always zero |

**Derived:** signed origins preserve the executable's 32-bit coordinate
arithmetic. The decoder returns them without applying J coordinate state.
The version, header length and zero-field checks limit support to the
observed layout; the native dispatcher itself checks only the `PM` prefix.

## Eight-bit stream

**Observed:** `0x413125` dispatches the type-2 image. Its eight-bit path
calls `0x412EE1`. Rows are decoded from top to bottom, each from left to
right. A command byte below `f8` is one literal index. Counts below are
unsigned bytes. The jump table at `0x412F70` defines these operations:

| Command | Following bytes | Output | Native branch |
|---|---|---|---|
| `f8` | index | One escaped index | `0x41309A` |
| `f9`, `fa`, `fb` | none | No pixels; consume the command byte | `0x413094..0x413098` |
| `fc` | n, first, second | Repeat the pair n+3 times | `0x413032` |
| `fd` | n, index | Repeat the index n+4 times | `0x412FF4` |
| `fe` | n | Copy n+3 indices from the same column two rows earlier | `0x412FC6` |
| `ff` | n | Copy n+3 indices from the same column one row earlier | `0x412F98` |

**Observed:** in this native eight-bit path, an escaped or run index of
`ff` becomes `f6`. The three checks are at `0x413004..0x413009`,
`0x413045..0x413057` and `0x41309C..0x4130A0`. Other indices remain
unchanged. Row copies operate on these decoded indices. This conversion
belongs to the indexed pixel path; the native 16/24-bit conversion paths
must be investigated separately before extending support.

| Operation | GA uses | GB uses |
|---|---:|---:|
| Literal | 18,675,654 | 13,813,800 |
| `f8` | 390,506 | 66,615 |
| `fc` | 201,850 | 92,619 |
| `fd` | 1,000,626 | 622,900 |
| `fe` | 704,485 | 389,799 |
| `ff` | 1,673,435 | 970,026 |
| `f9` / `fa` / `fb` | 0 | 0 |

## Palette and transparency

**Observed:** each palette contains 256 RGB triples, including groups
disabled by the mask. In `0x4176F7` a set bit enables a group of sixteen
entries; a cleared bit skips the same 48 source bytes. The indexed display
path updates entries 10 through 245 only (`0x4177A9..0x4177B6`). If the
caller enables transparent drawing with flag bit 3, the selected transparent
index also keeps its previous palette entry (`0x4177BD..0x4177D0`).

**Observed:** transparency is caller state. `0x413125` selects a temporary
indexed buffer and masked copy through `0x4130D1` when flag bit 3 is set.
The file supplies indices and RGB colours, not a per-pixel alpha channel.

**Derived:** `image::decode` returns the complete file palette and palette
mask. It preserves indexed pixels. Palette selection, reserved system
colours, transparent blits and J coordinate adjustments belong to graphics
state and compositing.

## Bounds and validation

**Derived:** the decoder rejects dimensions above 640x400 before allocating.
This is the largest image in the supported corpus, not an executable-enforced
image limit. Zero dimensions, overlapping header/palette ranges, copies
before available rows and runs crossing row boundaries return typed errors.
Allocation uses `try_reserve_exact`. Stream reads cannot borrow palette bytes.
Unsupported signatures, versions, depths and unverified header features also
return typed errors. The decoder does not allocate from the encoded length.

**Observed:** the unmodified native `0x412EE1` function was executed for all
1,222 entries in an x86 emulator. All 120,835,296 output indices matched,
with intact 64-byte output guards. The CRT routines and image instructions
were executed directly. 2,599 instruction/data items from 23 related functions
were checked against the pinned executable's original bytes.

The native output fingerprints use SHA-256 over each entry, in ascending
global link order: u32 link, four raw little-endian 32-bit geometry fields,
decoded indices, then all 768 RGB bytes. The stream contains no separators.

| Archive | Native output SHA-256 |
|---|---|
| GA | `6e2e774eede04465adc03e004eaeb469026ce8077ebfd9af29ae50a166d8a47e` |
| GB | `1b714b255fe71b4014c9665e4844028485ea73dd790c8121e10055c423854bc9` |

The dependency-free core corpus test uses FNV-1a-64 with offset basis
`cbf29ce484222325` and multiplier `100000001b3`. Its per-entry framing is
the same with the two little-endian palette-mask bytes inserted after
geometry. These values match the native-checked output:

| Archive | Archive FNV-1a-64 | Decoded FNV-1a-64 |
|---|---|---|
| GA | `91028ad85df3d527` | `860b7bb3fdbf685f` |
| GB | `c3b4f5315c42f016` | `18709a0e508db8e6` |

Set `SYSTEM35_SAMPLES` to enable this test. It checks both shared graphics
archives and prints a skip message when unset. The CLI archive regression
checks their SHA-256 identities independently. Synthetic tests cover every
stream operation, full RGB palette preservation, signed origins, bad headers,
every truncated prefix, reserved commands, invalid references and limits.

## Not tested

- Other runtimes, titles, PMS versions, nonzero unverified header fields,
  legacy PMS, VSP, QNT, BMP and sixteen-bit images.
- Native 16/24-bit display conversions, native behavior for invalid streams,
  or images exceeding the supported corpus's dimension limit.
- Allocation-failure injection. Header and stream validation do not establish
  that the original safely handles the same malformed input.
- Frame composition, palette fades, text rendering, command reachability
  outside the documented scenario paths, and computed loose-file names.
