# Desktop window and input

This page describes the Japanese System 3.5 1.00 runtime listed in
[the game inventory](../games/kichikuou-rance.md). Its SHA-256 is
`ac99fbcd47ae1ad1f8a6d16f55e76d8ca903ecc20f6172ddb7058b3822b01811`.
Both Japanese scenario sets use this runtime. Addresses below refer to
that executable.

## Window and presentation

| Status | Property | Native evidence |
|---|---|---|
| Observed | Class name `ALICE-SOFT SYSTEM3.5` | Registration at `0x4114D4`; pointer `0x43657C` refers to the string at `0x4365A8`. |
| Observed | Class style `0x2003` | `0x4114DE`: `CS_HREDRAW`, `CS_VREDRAW`, `CS_BYTEALIGNWINDOW`. The class has a null cursor, a `NULL_BRUSH` background and the procedure at `0x410D23`. `WM_CREATE` loads the standard arrow cursor. |
| Observed | Normal window style `0x00CF0000`, extended style 0 | `0x411EAB..0x411EBB`: `WS_OVERLAPPEDWINDOW`, including a sizing frame and maximize button. Mode 2 instead uses `0x00CB0000` at `0x411CF1..0x411D01`; mode 1 uses popup windows. |
| Observed | Initial viewport 640×400 | The graphics viewport is initialized to this size; see [indexed graphics](graphics.md). |
| Observed | Client resize and centering | `0x410822` makes two `MoveWindow` passes. Each uses the current outer/client borders and centers the client within `GetDesktopWindow`'s client rectangle. It uses the whole desktop rather than the work area. |
| Observed | Viewport changes request a new client size | `WV` dispatches at `0x4246B0`. `0x4194FF` calls `0x410822` when the viewport width or height changes. Changing only its source origin does not resize the window. |
| Observed | User resizing changes the destination only | `WM_SIZE` in `0x410D23` stores the low/high client-size words at `0x46D830` and `0x46D834`. The logical viewport stays separate. |
| Observed | Arbitrary independent horizontal/vertical scaling | Full repaint `0x418FB7` and partial repaint `0x418E87` use `StretchBlt`, `SRCCOPY` and stretch mode 3 (`COLORONCOLOR`). They fill the current client rectangle without aspect-ratio preservation or interpolation. |
| Observed | MT appends ` - System 3.5` | `0x41DC41` reads the scenario string and calls `SetWindowTextA`. The initial title is `System 3.5`. |
| Inferred | DPI-unaware logical coordinates | The executable has no manifest resource and no DPI-awareness initialization was identified. The desktop host explicitly uses an unaware thread context. Display-system scaling outside the client DC remains Windows behavior. |

**Observed at runtime:** the default normal window has style
`0x14CF0000`, including the system-added visible and sibling-clipping
bits, extended style `0x100` (`WS_EX_WINDOWEDGE`), class style `0x2003`,
a 640×400 client rectangle and a reported DPI of 96.

**Derived presentation:** `system35-desktop` converts each frame's indices
through its displayed palette into a top-down 32-bit GDI DIB. This retains
the palette's exact RGB values on a true-color display. The memory DC,
selected bitmap and previous selected object have one owner. A repaint
uses the same `COLORONCOLOR` operation as the native runtime. A viewport
size change requests a client resize; presenting another frame of the
same size retains a user resize. Windows' normal minimum window size
still applies.

**Observed:** when frozen (`0x4311CC`), repaint at `0x418FB7` fills the
client with BLACK_BRUSH. This also applies after a WV resize. A completed
white fade stays visible until a repaint is requested; freezing alone
does not submit a black frame. The host retains the frozen flag separately
from the last submitted DIB.

`set_title_bytes` passes the scenario's raw title bytes and the ASCII
suffix to `SetWindowTextA`. The active Windows ANSI code page therefore
affects the caption, as it does in the original. `set_title` is a separate
Unicode convenience API. The raw API rejects NUL bytes and titles longer
than 242 bytes before copying into bounded caption storage. It does not
reproduce a native stack overwrite or the separate 63-byte cached title.

The host validates frame dimensions and pixel count before allocation.
It supports the renderer's bounds of 8192 per side and 16 MiB of indexed
pixels. Invalid frames and Win32 failures return typed errors. The window
and its callback storage remain on the creating thread; `Window` is
neither `Send` nor `Sync`. Closing the window makes `pump` return false.

## Pointer queries

**Observed:** `IM` (`0x41C615`, pointer branch `0x41CB30..0x41CC26`)
reads `GetCursorPos`, converts through `ScreenToClient`, and tests the
half-open client rectangle: `0 <= x < width`, `0 <= y < height`.
It maps coordinates through `0x419079` using signed integer division:

```text
x = client_x * viewport_width / client_width
y = client_y * viewport_height / client_height
```

The viewport's source origin is not added. Left and right mouse buttons
are 16 and 32. Outside the client, IM leaves both coordinate destinations
and v0 unchanged. When inactive, it writes v0=0 without changing the
coordinates. The active flag comes from `WM_ACTIVATE` in `0x410D23` and
is read through `0x410680`.

**Derived input boundary:** window messages retain local button and key
state. No global keyboard or button state is queried. Capture keeps
button-release messages attached to the window during a drag. Lost
capture, cancellation, focus loss and deactivation clear held input.
`pointer_sample` supplies an optional in-client answer; a caller leaves
the IM coordinate destinations unchanged when it returns none. The
caller distinguishes inactive input when applying v0's native rule.
`pointer` is a convenience snapshot that retains its last coordinates
and reports zero buttons when no sample is available.

Menus use `menu_client_pointer`, which supplies the signed, unclipped
client pixel position in its low words. `client_size` supplies the current
destination dimensions. Bounds must be projected into those pixels before
testing; rounding the pointer to logical coordinates first can change a
boundary result. `menu_pointer` retains the logical-coordinate snapshot.
While device input remains inside the
window, its message coordinates are used. After a native mouse-leave
notification, the cursor position can still be converted to this window's
client coordinates. Application-posted mouse messages keep their supplied
coordinates. They do not request leave tracking against an unmoved system
cursor. Input source identification uses
[`GetCurrentInputMessageSource`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getcurrentinputmessagesource).

## Key snapshots and waits

**Observed:** the IK dispatcher is `0x41C615`, with modes at
`0x41C6B0..0x41CAC7`. Its keyboard bits are:

| Bit | Keys |
|---:|---|
| 1 | Up, numpad 8 |
| 2 | Down, numpad 2 |
| 4 | Left, numpad 4 |
| 8 | Right, numpad 6 |
| 16 | Enter |
| 32 | Space |
| 64 | Escape |
| 128 | Tab |

Mode 2 polls mouse bits only. Mode 3 polls keyboard bits only. Mode 6
combines both. Modes 0 and 1 wait through `0x422950`, which also combines
the bits but accepts mouse buttons only inside the client. The helper
waits for a pure confirm value of 16 to be released. Seeing cancel during
that release wait can change the returned word to 48. Mode 0 enables the
helper's initial 333 ms held-key repeat delay; mode 1 does not.

**Derived API boundary:** `Window::key(mode)` returns a nonblocking
snapshot of these bits. Scheduling, waiting and confirm-release handling
belong to the VM host. It reads only messages delivered to this window.
The original uses `GetAsyncKeyState`; its window procedure does not
maintain button or key state for these polls. Posting a mouse message to
the original alone therefore does not change its asynchronous button
answer.

## Menus

**Observed:** `0x422155` projects menu bounds into the current client
size. All four bounds tested by `0x4223F6` are inclusive. Its row index
is `(client_y - projected_top + 1) / projected_row_height`, where the
row height is `(choice_font_size + 4) * client_height / viewport_height`.
Only a changed mouse y coordinate refreshes the mouse selection and
inside test. A horizontal move alone retains that state.

On a highlight change, `0x4223F6` repaints the previous two outlines in
the choice background color at `0x4358C4`, then paints the new outlines
with the frame color at `0x4358C2`. Leaving the tested bounds or moving
past the last option erases the previous outline. Exit erases its outer
outline before returning the one-based option, or zero for cancellation.

The menu's input helper `0x4221C5` has a distinct bit layout: Enter=1,
right mouse or Space=2, Escape=4, Tab=8, left mouse=16, and an arrow-key
marker of `0x8000`. Arrow keys move the current option; left/right jump
to its first/last item. Only this arrow-present flag is retained for the
repeat comparison. Both repeat globals (`0x4383B4`, `0x4383B0`) survive
menu changes. The deadline comparison is unsigned. Any held arrow marks
the pointer state inside, even before its next repeat is due.
Changing direction while holding an arrow does not
reset the 1500 ms repeat deadline. Releasing and pressing again does.
Enter waits for release before
returning its confirmation bit. A left click selects after release.
Right mouse or Space without left mouse cancels. Escape alone does not
take the cancellation branch in this function.

**Observed:** inactivity makes `0x4221C5` return zero. The current row
becomes option one while the previous inside state is retained. Refocusing
without moving the mouse can therefore confirm option one.

**Observed:** menu exit at `0x4228C2` remembers the current row in
`0x4383B8`. If a new menu opens with the cursor outside, `0x4224A6`
targets the centre of that row, clamped to the final option. The enabled
flag `0x4383AC` starts at one. `0x422C41` calls SetCursorPos at each of
the interpolation steps in `0x4383CC`, advancing once per GetTickCount
change, then sets the exact target. The step count starts at 8 in the
executable's data; the application menu (`0x411392`, `0x4113A8`,
`0x4113BE`) offers 16, 8 and 2, and `0x41137C` turns the move off.
Signed division truncates each coordinate delta. No focus test precedes
the move (`0x422472..0x4224AD`), so a menu opened while the window is
inactive still moves the user's system cursor; `play` keeps this.
Hidden desktops can reject SetCursorPos; that remains a no-op rather
than a synthetic successful pointer movement. They can also reject
GetCursorPos. `0x422C51` ignores that failure and interpolates from an
uninitialized point; `play` starts at the target instead and still sets
it, so the menu opens. The computed path has
synthetic-clock coverage. Registry and application-menu changes to the
enabled flag and step count remain incomplete (M5).

The entry path retains the target's converted screen y as its initial
previous-y value (`0x422578..0x422582`). This permits a horizontal cursor
motion to refresh inside on the first client-coordinate poll. At exit,
the row can be a raw signed mouse quotient. Only the upper bound is
clamped on reopening; a negative remembered row can target above option
one. Enter snapshots the input signature before its release loop, and
that signature survives into the next menu.

## Platform boundaries

**Derived:** test builds (`cfg(test)` or the `testing` feature) use
`SYSTEM35_TEST_DESKTOP` to select an already existing non-input desktop.
Ordinary builds ignore this variable. The input desktop and `Default`
are rejected; no project-specific name prefix is required.
Construction opens one shared handle and each GUI thread attaches once,
before creating a window. It never creates a desktop or changes the
visible desktop. Window tests run serially on dedicated, joined GUI
threads. Isolated test runs set the variable and execute every window case.
CLI window tests additionally require `--features testing`. Without the variable, including in public CI, each window case
prints `SKIP` and returns before creating a window. A configured desktop
that is invalid or unavailable remains a test failure. Ordinary play uses the
calling thread's desktop when the variable is absent. IME is disabled
on the GUI thread and detached from the game window.

Testing builds also intercept Windows prompt sounds inside the isolated
process. MessageBox does not use the game's audio capture sink. Its flags
and visuals stay intact; no system volume or audio session is changed.
The current OS's actual About dialog is checked against the intercepted
call counter. This does not establish the routes of other Windows builds.

## Application menus

**Observed:** the normal menu resource is `SETSYSTEM1`; resources 256 and
257 select fullscreen and fixed-window variants. The pinned runtime also
supplies its icon, ANSI message strings and staff dialog 6. The player reads
these resources as data after verifying the entire executable; they are
not bundled or extracted to the game directory. The menu adds 20 pixels
on the tested desktop while preserving the 640×400 game client.

| Command IDs | Native behavior (`0x410D23`) |
|---|---|
| 0..7 | 50%, 75%, 100%, 125%, 150%, 160%, 200%, 250% |
| 20 | Indexed DIB export, `0x4196B9`: ALCG0000.BMP through ALCG9999.BMP |
| 101 | Toggle skip until the next choice; A skips waiting, IK0 returns 0; IK1/2/3 and a new choice reset it |
| 102, 114, 115 | Resizable, fullscreen, fixed window; `0x41190B` |
| 112 | Post WM_CLOSE |
| 113 | Native version message box |
| 501, 503, 504 | Enable automatic cursor motion with 2, 8 or 16 tick steps |
| 502 | Disable automatic cursor motion, retaining the count |
| 1100, 1101+ | Default font, then enumerated Japanese faces; `0x410C31`, `0x410C9D` |
| 444 | Staff dialog after two cancelled quit questions; `0x410B7C` |

**Observed:** normal menu items do not gain checkmarks when selected.
The current window-mode entry is disabled by its resource. Fullscreen
disables scaling and exposes the menu at y=0; attaching it reduces the
client height by 20 pixels. Deactivation returns to the remembered windowed
type. No accelerator resource exists; Windows handles menu mnemonics.
Font enumeration selects charset 128 and excludes vertical `@` faces.
Debug items 1000..1003 and debug dialogs remain hidden in normal startup.

**Derived host boundary:** fullscreen uses a black owned popup and a
centered game popup. No display-mode, system-palette, cursor-clip or desktop
setting changes occur. Menu geometry and controls are Windows-drawn.
The native ANSI text is passed to the same ANSI APIs, including its
code-page-dependent appearance. The game-drawn menus remain indexed
pixels. Image export uses the DIB palette and bottom-up 8-bit rows, including
the native lack of row padding. Settings and save locations are documented
in [ASD saves and settings](asd.md).

**Incomplete:** custom cursors; palette devices; other runtime builds;
and physical-device input on a visible
desktop or at a DPI other than 96. Matching synthetic window messages
does not establish those paths.
