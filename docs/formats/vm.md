# S350 execution

Native addresses below refer only to the Japanese System3.5 1.00 runtime,
SHA-256 `ac99fbcd47ae1ad1f8a6d16f55e76d8ca903ecc20f6172ddb7058b3822b01811`.
The interpreter currently implements the startup subset. A complete text
playthrough and native runtime comparison remain **incomplete**.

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
  random results. The core uses only the standard library. The CLI locates
  scenario ALD volumes, loads the requested link, decodes it with `Page`,
  and steps the VM. Instruction lookup and CALI parsing remain in `sco`.
- **Derived event boundary:** the core returns byte-oriented literal message
  events with their page and offset. The CLI expands compact kana and
  decodes the caller's code page, default Shift_JIS. Source bytes are never
  interpreted as UTF-8 by the VM.
- **Observed choice design:** `$` uses global open/closed state at
  `0x438394`, including across page calls (`0x421F52`). Opening records a
  target; closing commits accumulated text. `]` selects and jumps
  (`0x422006`). The text-host design exposes a choice event to the CLI,
  which reads a one-based number or a supplied answer sequence. Choice
  execution and this CLI interaction are not implemented yet. They must
  not use the static decoder's page-local choice flag as runtime state.
- **Derived hang guard:** `--step-limit N` defaults to 1,000,000 steps since
  the last emitted message. Messages reset it. Choice events must also
  reset it when implemented. Reaching the limit returns a typed error.
  It is an interpreter guard, not a native timeout.

Allocations use fallible reservation. Fixed capacities are bounded by the
native banks: 8192 variables, 256 array slots, at most 65537 words per
array, 5000 string slots and 8192 call-stack bytes. Literal runs are limited
to 255 bytes plus the native terminator buffer. No page-wide owned
instruction cache is built. Each page load is bounded by its actual ALD
entry size; malformed offsets and ranges return errors.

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
| `R` | Text-row boundary. The terminal already terminates each emitted literal event. |
| `ZZ0` | Halt without evaluating the retained unread `40 7f`; `0x41EAB1`. |

**Derived safety boundary:** empty, overflowing or mismatched call frames
return typed errors. Native stack overreads and invalid pointers are not
reproduced. Jumping into an instruction or executing static data also fails.

## Text-host substitutions

All substitutions below are counted as stubs, including commands whose
numeric result is consumed by the scenario. Host effects are distinct from
implemented scenario control flow.

| Command | Native basis | Current text host |
|---|---|---|
| `ZT1`, `ZT2..5` | `0x41DF40`: set tick origin; read elapsed/100, 3*elapsed/100, 3*elapsed/50, elapsed/10 into the referenced variable. | The formulas use a virtual clock. Each VM step advances it one millisecond. Timer reads remain nonzero after sufficient execution and polling terminates. |
| `Y3` | `0x41E0CC` calls `0x42453D`; waits in 60-Hz units and returns input bits to v0. Values 10000/10001 select input-break behavior. | Normal waits advance virtual time immediately and return v0=0, the native no-key result. Mode changes are ignored. |
| `Y4` | `0x42461B`: Park-Miller state update, multiplier 16807, modulus 2147483647; result is trunc(state*upper/2147483647+1). | Same recurrence and range with deterministic initial seed 1. Native seeds from GetTickCount. A zero upper bound returns 1. |
| `Y1` | `0x41E0CC` delegates to the text-window routine. | No terminal window effect. |
| `MT`, `MV` | `0x41DC41`, `0x41DCF7`. | Consume title/volume arguments; no window or audio effect. |
| `WW`, `WV` | `0x4246B0`. | Consume surface/window dimensions; no allocation of graphics surfaces. |
| `B1..4`, `CC`, `CF`, `CS` | `0x41B8C0`, `0x41BD8E`. | Consume window/drawing arguments; no pixels are drawn. |
| `J0`, `G0`, `PC`, `SP` | `0x41CDB5`, `0x41B192`, `0x41CFD4`, `0x414A5D`. | Consume drawing, palette and sound arguments; no device effect. |
| `ZC`, `ZM`, `ZS`, `ZE`, `ZD0`, `ZD1`, `ZG` | `0x41E55E`; `ZG` sets a reference index through `0x4233B0`, without writing a result to that variable. | Display, diagnostic and input bindings have no platform effect. |

**Inferred environment:** the virtual clock, seed and absence of key presses
define a reproducible terminal run. They are not measurements of native
elapsed time or an assertion that every environment takes identical paths.
Startup performance variables differ from a real graphics host. Native
runtime message-order comparison has not been performed.

## Current limits

`run <game-data-dir>` accepts `--trace`, `--max-lines`, `--step-limit` and
`--encoding`. Coverage on stderr counts VM steps, distinct attempted
commands, stub calls and unimplemented attempts, including on failure.
Adjacent literal records split by labels coalesce when reached in sequence.
Unknown effects are not treated as successful stubs.

**Observed JP-CD result:** startup emits 54 literal events used to populate
the offscreen font cache, then returns an unimplemented `LP` error on page
33 at `0x99d`. They are not story dialogue. All 54 events match `sco text`
at their executed page/offset. The real regression pins the first eight
events, all 54 events and the stopping location using counts and hashes.

**Incomplete:** H/X buffer insertion and delayed native message flushing,
choices, dynamic operand layouts and cross-page `$` state, remaining
commands, save queries, configurable string dimensions, native diagnostic
effects, JP-update execution and the runtime oracle. Graphics, audio and
full playthrough behavior are also unimplemented. Full-page static decoding
still rejects runtime-dependent layouts before execution. The decoder must
gain a runtime-aware entry at its own boundary before those pages can run.
