# Drawing and wait timing

The observations below apply to the Japanese CD and update data sets with
the engine executable SHA-256
`ac99fbcd47ae1ad1f8a6d16f55e76d8ca903ecc20f6172ddb7058b3822b01811`.
Addresses are virtual addresses in that executable. **Observed** describes
machine instructions or execution of those instructions; **derived**
describes a schedule computed from them.

## Clock and timer reads

**Observed:** the drawing effects, text delay, Y3 wait and ZT timer use
`GetTickCount`, through the import thunk at `0x42BF35`. The executable has
no imports for `timeGetTime`, `QueryPerformanceCounter` or `Sleep`.

**Observed:** `0x41DF40` implements the ZT timer. `ZT1 n` stores
`GetTickCount() - n` as the origin. The other selectors subtract this
origin with wrapping 32-bit arithmetic and store a 16-bit result:

| Selector | Result |
| --- | --- |
| ZT2 | `elapsed / 100` |
| ZT3 | `wrapping_mul(elapsed, 3) / 100` |
| ZT4 | `wrapping_mul(elapsed, 3) / 50` |
| ZT5 | `elapsed / 10` |

The multiplications retain the low 32 bits before division. A real-time
host supplies the clock without advancing it once per VM instruction.
The terminal and frame renderer retain a virtual clock.

## Palette fades

**Observed:** the PF/PW dispatcher at `0x41CFCB` narrows both the duration
and input-break operands to bytes. The fade helper is `0x417897`.
The target palette and completed frozen state are:

| Selectors | Target | Frozen after return |
| --- | --- | --- |
| PF0, PF2, PW0, PW2 | Logical palette | No |
| PF1, PF3 | Black | Yes |
| PW1, PW3 | White | Yes |

**Observed:** with a nonzero duration byte `d`, the helper calculates
`interval = floor(100 * d / 3)` milliseconds. This is the interval for
each of eight palette steps. Step one is drawn immediately. The helper
waits after every step, including step eight, then submits the completed
palette once more and returns zero.

**Derived:** step `s`, numbered 1 through 8, is due at
`(s - 1) * interval`. Completion and the final repeated presentation are
due at `8 * interval`. For `d = 1`, the ideal presentation times are
`0, 33, 66, 99, 132, 165, 198, 231, 264` ms. Clock granularity and the
cost of the drawing calls can delay an individual presentation. Each
deadline remains relative to the original start; drawing time is not
added to the next interval.

**Observed:** the displayed palette is the interpolation source. For
each RGB component the step is
`target - trunc_toward_zero((8 - s) * (target - source) / 8)`.
The same components are written into the DIB colour table.

**Observed:** PF2/3 and PW2/3 test input through `0x422950(0)` before
each step when the input-break byte is nonzero. The first nonzero mask
is returned unchanged to v0. The not-yet-drawn steps and final repeated
presentation are omitted. The displayed palette remains at the last
completed step. The selector still sets its frozen state after this
early return (`0x417C59`, `0x417C7F`, `0x417CA2`, `0x417CC8`).
There is no input test inside the interval after a palette step.

**Observed:** a zero duration copies entries 0 through 254 immediately,
retains displayed entry 255, performs one presentation and returns zero.
This path does not poll input.

**Observed:** the helper temporarily clears the frozen flag and presents
the full viewport through `0x418FB7`. Later drawing helpers normally
suppress presentation while frozen. They can still change the DIB.

## CE reveals

**Observed:** the handler at `0x41BF88` passes nine word operands to
`0x418B34`. Its table at `0x43127C` selects the four helpers below.
The eighth operand is unused. A nonzero ninth operand enables input
break. All source and destination coordinates refer to the same DIB.

Let `(sx, sy, w, h)` be the source and `(dx, dy)` the destination.
Each partial copy uses the DIB as it exists at that moment. It does not
read from a snapshot saved at the start of CE. Overlapping copies can
therefore change what a later step reads.

| Effect | Helper | Partial copies, in execution order | Fixed interval |
| --- | --- | --- | --- |
| 1 | `0x4198C0` | For `r = h, h-4, ... >= 0`: copy `(sx, sy+r, w, h-r)` to `(dx, dy)` | None |
| 2 | `0x41997B` | For `r = h, h-4, ... >= 0`: copy `(sx, sy, w, h-r)` to `(dx, dy+r)` | None |
| 3 | `0x419A3B` | For `o = 0, 2, ... < h`: copy source row `sy+o` to `dy+o`, then source row `sy+b-o` to `dy+b-o` | 10 ms per pair |
| 4 | `0x419B84` | For `o = 0, 2, ... < w`: copy source column `sx+o` to `dx+o`, then source column `sx+b-o` to `dx+b-o` | 10 ms per pair |

**Observed:** in effect 3, `b = h-1` for even heights and `h-2` for odd
heights. Effect 4 uses the same formula with width. An odd dimension
therefore produces a final reverse row or column at offset -1.
GDI clips individual copies against the DIB allocation. This row or
column is not clipped merely because it lies outside the CE rectangle.

**Observed:** effects 1 and 2 impose no clock wait. The first partial
copy has zero height. Each copy is followed by a dirty-rectangle
presentation and, when enabled, one input poll. Effects 3 and 4 execute
both copies before presenting their two dirty rectangles. They then
poll input at least once and continue polling until the pair's deadline.
The first pair is immediate. Subsequent deadlines advance by 10 ms,
without adding drawing time.

**Derived:** effects 3 and 4 run `ceil(axis / 2)` pairs. Pair `i` is due
at `10 * i` ms and finishes its wait at `10 * (i + 1)` ms.
Effects 1 and 2 have `floor(h / 4) + 1` partial copies, with no imposed
duration. A host must retain every due event in execution order.

**Observed:** every uninterrupted effect ends with another full copy of
the requested source rectangle to the destination, followed by a
presentation. It returns zero. Input interruption returns the first
nonzero mask unchanged and skips this final copy. A frozen scene still
executes copies and waits but `0x418E87` suppresses their presentation.

**Observed:** `0x418E87` presents only the changed rectangle using
`StretchBlt`. Presenting the entire DIB after each scanline would expose
other DIB changes before the corresponding native presentation.

It projects destination origin and extent independently with integer
division. The source stays in DIB coordinates; the client DC clips output.
The host converts the source DIB once per batch, then submits each region.
At non-integer scale, a full-frame resample can differ at the region edge.

**Observed:** effects outside 1..4 reach the notice branch in `0x418B34`
and return zero without copying. The scenario continues. The host reports
that notice on stderr instead of opening a dialog, in both render and play.

## Y3 waits and text pacing

**Observed:** the Y handler at `0x41E0CC` treats `Y3 10000` and
`Y3 10001` as mode changes through `0x424530`. They disable and enable
input break, respectively. The initial mode is enabled. These mode
changes do not overwrite v0.

**Observed:** other Y3 values call `0x42453D` with the low 16 bits of the
argument. The deadline is `start + floor(1000 * units / 60)` ms.
Each loop first checks the deadline, then dispatches a pending message
and samples input. Left mouse or Enter accumulates bit 16; right mouse
or Space accumulates bit 32. These bits remain accumulated after the
keys are released. With input break enabled, the first nonzero result
ends the wait. With input break disabled, the complete duration elapses
and the accumulated result is still returned to v0. A zero-length wait
does not sample input. Arrow keys, Escape and Tab are not Y3 inputs.

**Observed:** after dispatching a peeked message, `0x424598..0x42459B`
compares its `wParam` with 16. Equality ends Y3 before sampling input,
returning the mask accumulated so far, independently of input-break mode.
This includes Shift key-down, character U+0010 and middle-button movement.
It is a message-parameter test, not a test for a particular message kind.
The input helper `0x422950` used by A and interruptible effects does not
share this test.

**Observed:** delayed text uses `0x424343`. `ZW` sets the drawing mode
through `0x4242C8`; only values greater than one can select per-glyph
drawing. A nonzero millisecond delay at `0x44A1E0` is also required.
The first glyph is immediate, followed by one delay; subsequent
deadlines advance by the same delay. `ZH` controls the single-byte/raw
conversion flag at `0x44A1F0` on this delayed path. The delay starts at
zero in this executable. The setter at `0x4242A3` has no direct callers
in the executable, so changing ZW alone does not add a text delay.

**Observed:** A calls `0x42162B`, which draws a fixed custom 16-by-16
glyph, code EC9D, at the current message window's inclusive right and
bottom coordinates minus 16. `0x418250` selects its built-in bitmap;
`0x4182C0` writes set bits in the wait-marker colour, initially 255,
and leaves unset bits transparent. `ZC7` changes this independent colour
through `0x421615`; `ZC1` changes the text colour instead.
The bitmap writes the raw low-byte palette index. It does not apply
the GDI colour translation used by ordinary text, including the
255-to-246 colour alias.
There is no animation timer for this
marker. A waits through `0x422950(1)`, then its caller at `0x41B12F`
clears the message window when the engine remains active. In this
waiting mode, `0x422950` arms a repeat flag when the previous input mask
was zero. When the previous mask is nonzero and that flag is armed, it
waits 333 ms and clears the flag before sampling again. Its mask also
includes arrows, Escape and Tab.

### Wait-marker resource

**Observed:** the bitmap belongs to the player's executable. It is not
included as a project asset. The verified PE layout is:

| Field | Value |
| --- | --- |
| File size | 274432 bytes |
| COFF timestamp | 2388140397 |
| Image base | `0x400000` |
| SizeOfImage | `0xE0000` |
| Section name | `DATA` |
| Section RVA / virtual size | `0x30000` / `0x64000` |
| Section raw offset / raw size | `0x1CA00` / `0x1FA00` |
| Bitmap RVA / file offset / length | `0x3125C` / `0x1DC5C` / 32 bytes |

**Observed:** `0x418258` compares the byte-swapped glyph code against
EC9D, then `0x41825F` loads bitmap address `0x43125C`. The A call site at
`0x42169F` reads the message window's right and bottom coordinates,
subtracts 16 from each and passes the code at `0x438334` to `0x41855D`.
The font setup at `0x418074` receives width 16, height 16 and weight
parameter 5, which requests a GDI weight of 500. The custom bitmap path
uses its own one-bit rows rather than a GDI glyph outline.

**Derived:** a host can locate these 32 bytes in a verified executable
by converting the RVA through the PE section table. It must check that
the complete range is file-backed before reading it. A zero bitmap,
another executable layout or a missing file is not an equivalent
substitute for this resource.

The CLI validates this resource before creating its window. It searches
beside the data and in the parent directory, ignoring auto-discovered files
of other builds. If neither matches, it fails with `--runtime` guidance.
An explicitly selected mismatching file names the expected build in its error.

## Image counters

**Observed:** ZG is an image-load counter binding, through `0x4233B0`.
It does not bind pointer input. The initial binding is disabled.
After a nonzero image entry is found, `0x42373D` resolves the bound
variable's array base through `0x423D2D` and increments word `image_id`
with 16-bit wrap. Resolving this base ignores the variable's current
array index. A missing entry and image zero do not increment it.

## Host schedules

**Derived:** `system35_host::timing` expresses the palette and reveal
deadlines independently of a window. Elapsed time selects the due fade
step or number of reveal events. Synthetic clocks exercise the points
immediately before, at and after a deadline, interruption, overlapping
copies and final repeated presentations. Presentation and input remain
services of the host.

**Observed:** PF, CE and Y3 add their durations to the clock with
32-bit wrap, then compare the current clock and the absolute deadline
as unsigned integers. If a deadline wraps below the current clock,
that wait finishes immediately. Hosts preserve this early completion;
the ordinary elapsed-time tables above assume no clock wrap.
