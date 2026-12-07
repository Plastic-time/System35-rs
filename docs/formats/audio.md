# Audio

The addresses below refer to Japanese System3.5 1.00, `SYSTEM35.EXE`
SHA-256 `ac99fbcd47ae1ad1f8a6d16f55e76d8ca903ecc20f6172ddb7058b3822b01811`,
and its `MAKO32.DLL`, SHA-256
`45ed457e9308e78ff049ba1614fcb93c533d6a01b9d031c520ece9fb9ca41850`.
The scenario update changes the SA archive, not these audio implementations.

## Sources and inventory

**Observed:** the shared WA archive contains 51 RIFF/WAVE PCM entries.
All are mono, 22050 Hz. There are 48 unsigned 8-bit entries and three
signed 16-bit entries. Their PCM totals 2,139,018 bytes. Every file has a
16-byte `fmt ` chunk followed by `data`; no loop chunk is present.
Two odd-length data chunks have a trailing RIFF padding byte.
ALD link numbers have holes: a sound number is the one-based global link,
not its position among these 51 entries.

**Observed:** loader `0x413D2B` selects resource class 2 and resolves
`id-1` through the configured W archive slots. `SP` copies the format from
offsets 20..35, the data length from offset 40, and the PCM from offset 44.
This path assumes the fixed header rather than walking RIFF chunks.

**Derived:** the safe reader supports integer PCM RIFF/WAVE, preserves
the sample bytes, and validates RIFF/chunk extents, alignment and declared
sizes before allocating. Invalid headers, truncation and resource limits
have separate error variants. Generic WAV support also accepts additional
padded chunks and 24/32-bit integer PCM; those extensions are not a claim
about the original loader. Compressed ripped tracks decode to signed
16-bit little-endian PCM in the host.

The host uses Symphonia 0.5.5 (MPL-2.0) for FLAC, Ogg Vorbis and MP3.
Only those format and codec features are enabled. WAV, raw CDDA and the
core audio state use the standard library.

**Observed:** the distribution disc has one data track and 28 CDDA tracks.
Its CUE names a BINARY raw image with 2352-byte sectors. BINARY CDDA uses
signed 16-bit little-endian samples, stereo, 44100 Hz. The reader streams
the selected physical track from INDEX 01 to the next INDEX 01, or to
the image's end. INDEX 00 remains part of the preceding track's extent.
An explicit PREGAP or POSTGAP is metadata and does not insert bytes into
the image. FLAGS may list DCP, 4CH, PRE and SCMS; pre-emphasis is not
undone. CDTEXTFILE is ignored. A MODE1/2048, MODE2/2048 or MODE2/2336
data track is accepted only in a FILE of its own, which is never opened.
A track that continues into the next FILE (the gap layout some rippers
write) and FILE types other than BINARY are unsupported, so automatic
search skips such a sheet.
[CUE FILE byte order](https://www.gnu.org/software/ccd2cue/manual/ccd2cue.pdf#page=51)
distinguishes BINARY from big-endian MOTOROLA; the latter is unsupported.

## Commands

**Derived from observed instructions:** E is a CALI word, R a resolved
variable destination, and raw a literal byte. Helper return codes are
ignored unless a write is explicitly listed below.

| Command | Entry | Behavior |
|---|---|---|
| `SS E` | `0x414F4B`, `0x413A04` | An identical request does nothing. A different request stops the old CD track. Zero stops; n selects physical track n+1. The requested scenario number is stored even if there is no disc. |
| `SL E` | `0x414B92` | Set the remaining total plays. Zero stores -1 for infinite repetition; the initial value is -1. |
| `SF raw` | `0x414AF4` | Modes 0 and 1 both stop CD music, clear the current number, and restore infinite repetition. Neither mode fades. Other modes do nothing. |
| `SR E R` | `0x414F09` | Consume the first E without using it. Write four contiguous words: current scenario music number, low word of remaining plays, zero, zero. |
| `SC R` | `0x414BBA`, MAKO `0x41013E` | Write scenario track number, track-relative minute, second, and 75-Hz frame. An unavailable position writes four 999 words. |
| `SP E E` | `0x414C42`, `0x413FF2` | Replace the one effect voice. The second argument is total plays; zero repeats indefinitely. No variable result. |
| `SQ E E E` | `0x414D0B`, `0x41431D`, `0x4141AC` | Interleave two effects, then play with the third argument's repeat count. Short sides use unsigned silence 0x80. |
| `SM E` | `0x414DCB` | Preload an effect without playing it. |
| `ST E` | `0x414C7D`, `0x41460A` | With an active effect, wait through a fade lasting 100*E milliseconds, then stop it. Zero stops immediately. With no active effect, return immediately. |
| `SU R R` | `0x414CA8` | Write effect-active first, then the low word of the device's consumed playback milliseconds, including accepted repeats. The second write wins if the references alias. |
| `SV E (E or R)` | `0x414D5A` | Bit 2 selects query R rather than set E. Bits 0/1 select left/right. Set uses the value's low byte times 257. Query both returns right8 + floor(left8/2). |
| `SO R` | `0x414E5F` | Write six contiguous capability words. The original clears all six, then fills channels and two volume-support bits. |
| `SW R E E E` | `0x414E98`, `0x414944` | Query channels 1/2, rates 11/22/44 meaning 11025/22050/44100, and widths 8/16. Invalid combinations write 0. Native device results 0/32/other map to 2/1/99. |
| `SI raw` | `0x414B45` | Modes 0/1 write v0=0, mode 2 writes v0=1. Other modes leave it unchanged. No MIDI playback is started. |
| `SA raw E` | `0x414DF8` | Retain PCM cache KiB (mode 0), stereo work-buffer KiB (1), or cache slots (2). The native allocator frees on zero. Other modes do nothing. |
| `MV E` | `0x41DCF7` | Store the zero-extended word. The inspected runtime has no direct reader of this storage; this does not establish a movie-volume effect. |

**Observed:** each SA contains `SS` 1245 times, `SP` four times, `SQ`
twice, `SM` four times, `SL` twice, `SW` once, `SR` six times, `SC` twice,
and `MV` once. These are static counts, including unexecuted code.
Direct `SS` constants cover 0..28 except 22; variable requests prevent
treating that omission as an unreachable track. The battle's ordinary
`SQ` assignments select existing mono 8-bit effects.

**Observed:** successful MCI notification `0x3B9`, wParam 1, reaches
`0x413980`: infinite CD music restarts; a finite count decrements and
restarts while positive. Exhaustion clears current music and restores -1.
WOM_DONE `0x3BD` reaches `0x413F7D`, which repeats the same effect buffer
or resets, unprepares and closes it after the final play.

**Observed:** the effect callback uses the current global handle and
header. It does not reject a DONE posted for an earlier voice. Resetting
a pending buffer posts DONE; closing the device posts CLOSE. A queued
old DONE can therefore close a newly started single-play effect. A
naturally returned buffer is not returned a second time by reset.
These are separate physical-return and message-dispatch transitions.
[Reset documentation](https://learn.microsoft.com/en-us/windows/win32/api/mmeapi/nf-mmeapi-waveoutreset)
describes the return of pending buffers.

**Observed:** before opening a replacement effect, `0x413FF2` resets and
closes the old device, then loads the replacement. After a successful load it has a
3000-ms deadline while ready is zero and the application guard is set.
It dispatches only WOM_CLOSE `0x3BC` during this wait. Ready's executable
initial value is **one**. The ordinary FIFO also contains WOM_OPEN
`0x3BB`, which does not set ready. After write the engine clears ready;
a subsequent close can set it again. The deadline is not a mandatory
three-second delay. The software host retains these three logical
messages over its persistent output device.
[Window-message documentation](https://learn.microsoft.com/en-us/windows/win32/multimedia/using-window-messages-to-manage-waveform-audio-playback)
distinguishes OPEN, CLOSE and DONE.

**Derived:** a completed ordinary command dispatches at most one message
in its epilogue, including the inline `H`/`X` text handlers. Literal text
and the extra VM message-flush event do not. Y3, input polls, menu input and active ST
waits have their own dispatch boundaries. The 333-ms key-repeat busy
wait and menu cursor motion do not dispatch. Timed reveal/effect loops
dispatch only through their enabled input-break checks.

**Derived:** `ST` preserves the stored gain. While elapsed e is below
T=100*E, its output left is `low16(low32((T-e)*stored_right)/T)` and output
right uses stored_left. The DWORD product wraps before division. At the
deadline it restores the stored volume, then closes the voice. Completion
during the fade does not shorten its wait.
Accepted repeated writes retain the same fade deadline and initial gain.

## CD driver and missing media

**Observed:** MAKO's MIDI and PCM exports are constant-return stubs.
The inspected game imports its CD functions. `PlayCD` at `0x410293` sets
MCI time format 10 (TMSF), queries the number of tracks, and plays FROM
the physical track TO the next physical track. Physical track 29 omits
TO. The window callback is truncated to 16 bits. `StopCD` at `0x410341`
stops only when STATUS says playing or paused.

**Derived:** disc-open failure does not abort scenario execution. `SS`
still stores its requested number; `SC` writes four 999 words, and no
completion notification decrements the loop count. Out-of-range requests
are also not native VM faults: MAKO takes the low eight bits of n+1 for
FROM, but checks the full n+1 when deciding whether to omit TO.

## Automatic music discovery

**Inferred host policy:** `play`, `run` and `render` look for a player's
own sources. Only `play` creates output. No mounted drive or external
program is needed.

1. Inspect the canonical game directory, then at most three parent
   directories.
2. Within each root, visit child directories breadth-first through depth
   two. Sort names case-insensitively, then by their native names. Skip
   symbolic links. Do not enter drive roots or collection/system folders
   named Games, Galgame, Users, home, Desktop, Documents, Downloads,
   Program Files, Program Files (x86), tmp or temp.
3. Prefer a valid CUE with its `.img`/`.bin` over numbered ripped tracks.
   Among sources of the selected kind, use the first found, which is the
   nearest to the game, and report the others in a notice.
4. For ripped `.wav`, `.flac`, `.ogg` and `.mp3` files, the final ASCII
   decimal run in the filename stem is the physical track, 1..99.
   `Track02.wav` and `kichiku_02.mp3` both mean physical track 2. A version
   suffix is not a track: `kichiku_05_v2` is track 5 and `theme_v3` has no
   track. A stem that does not end in digits may start with one or two
   digits and a separator, as in `02 - Opening`. Track 1 is not music. Do
   not add another offset to filenames.
5. When one directory holds a track in several formats, the lossless file
   wins in the order WAV, FLAC, Ogg Vorbis, MP3. Two files of one format
   for one track are reported, and the first in name order is used.

`--music <cue-or-directory>` overrides discovery. A CUE's image paths
must stay below its directory. A directory search never fails. A CUE with
a missing image or an unsupported layout is skipped silently. An invalid
sheet, an unreadable directory or a directory with more than 2048 entries
is skipped with a notice. The search stops after 128 directories and
keeps what it found. Only an explicit CUE file override reports its own error.
A CUE sheet that is not UTF-8 is read when its FILE names are ASCII, since
cue directives are ASCII; a non-ASCII image name in another encoding is
unsupported rather than guessed. If nothing is found, execution continues
with effects, and one notice lists the searched directories and accepted
layouts.

During play, a track that cannot be read, decoded or played (for example
more than two channels) stays silent with one notice per track, like a
damaged CD track. An output device failure stops live sound with one
notice; the game continues without sound.

## Software output and traces

**Inferred host policy:** one independent worker mixes one
music voice and one effect voice, and feeds an injected sink in blocks of
at most 10 ms. The target output queue is 50 ms; queues above half a second
fail explicitly. Status queries use consumed output frames, excluding
queued audio. A barrier preserves command/query order.

A replacement is cut before metadata or PCM I/O. A short-lived loader
thread performs source I/O while the mixer continues supplying the other
voice. Preloading does not cut an active effect.

The desktop sink uses callback-free waveOut at 44100 Hz stereo signed-16.
It owns copied PCM and headers through successful reset/unprepare/close.
It never reads or changes the system's volume. Effect gain is software;
music stays at source level. Rate conversion selects source frames and
sums with saturation. CDDA itself needs no rate conversion. Equality with
a particular Windows driver's resampler or endpoint mixer is unmeasured.

The source callback exposes each effect buffer before conversion or
mixing, including attempted repeated writes. An acceptance callback
distinguishes accepted buffers from busy-header rejection. Capture sinks can compare these exact
bytes with the original waveOutWrite buffers. A separate sink method
receives the combined stereo output. Neither `run` nor `render` opens a
device. Builds with the `testing` feature reject real output and use
capture sinks.

`--trace` emits `audio` rows with page, PC, command, action, physical
track/effect link, total repeat count (zero infinite), left/right gain,
the separate stored MV word, fade duration, virtual milliseconds and
source availability. Headless instruction time and Y3 waits retain the
VM's deterministic virtual clock. Live output uses its independent
consumption clock. Runtime notifications are not dispatched twice when
the VM subsequently observes a repeat or end.
An effect's physical EOF freezes its consumed position and queues DONE.
Logical active and repetition change only when that message is dispatched.
Effect Repeat/End trace time is the dispatch time, not the return time.

## Bounds and remaining differences

PCM allocations are limited to 256 MiB per source; WAV/compressed input
is limited to 512 MiB. Raw disc images are seekable and are not read in
full. CUE text is limited to 64 KiB. The host's effect cache is bounded
to 16 MiB and 256 entries, separately from the retained `SA` settings.

Before invoking a compressed-format probe, the host validates metadata
against real file, block, tag and packet extents. Metadata is bounded to
16 MiB and 4096 entries per source. An MP3 duration estimate without an
explicit frame-count header is replaced by a packet scan; it is not used
to trim or reject decoded audio. Effect message queues are bounded to
65,536 entries. Headless waits or music clock advances requiring more
than 65,536 dispatches fail with a typed bounds error.

The original's first single-channel `SV` set can read an uninitialized
stack word; the VM returns an unimplemented-command error for that case.
An inactive failed `SU` position read is also native uninitialized data;
the virtual host reports zero. Missing effect sources are unavailable
rather than reproducing a stale native active flag after load failure.
A repeated write against an in-queue effect header is rejected by the
software device without retry or restart. The already-decremented repeat
count is retained; a real driver's result for this case is unmeasured.
`SQ` currently requires two mono 8-bit sources at one rate. The original
interleaves other inputs as bytes and has a mono fallback if its malformed
stereo format is rejected by the driver. That device-dependent fallback
is not reproduced; the scenario's ordinary `SQ` inputs fit the supported
subset. Device loss/recovery and endpoint listening remain unmeasured.

Further known differences:

- `SS` with n+1 above 255 whose low eight bits name the last track (29)
  plays track 29 here. The original compares the full n+1 when deciding to
  omit TO, so it sends FROM 29 TO 30, which fails and stays silent.
- Headless music repeats and the final end take effect at their exact
  virtual time. The original applies them when the next handler epilogue
  dispatches the MCI notification, so an `SR` in between can still read
  the earlier count.
- The original's `SP`, `SQ` and `SV` do nothing, and its `SV` query writes
  0, when no wave device exists (`dword_430FEC`). The engine always acts
  as if a device exists.
- The original's `SV` query reads the device volume, which before any
  effect is the first device's real volume. The engine reports its stored
  gain, initially 0xFFFF on both sides.
- The original's `SU` asks for milliseconds. A driver that answers in
  another time format makes it report that value as milliseconds. The
  engine always reports milliseconds.
