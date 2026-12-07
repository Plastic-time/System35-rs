use std::cell::{Cell, OnceCell, RefCell};
#[cfg(any(test, feature = "testing"))]
use std::ffi::c_void;
use std::marker::PhantomData;
use std::mem::ManuallyDrop;
use std::ptr::{null, null_mut};
use std::rc::Rc;
#[cfg(any(test, feature = "testing"))]
use std::sync::OnceLock;

use system35_host::{Frame, MAX_PIXELS, MAX_SIDE, Palette, Rect, Surface};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Console::{
    GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
#[cfg(any(test, feature = "testing"))]
use windows_sys::Win32::System::StationsAndDesktops::{
    CloseDesktop, GetUserObjectInformationW, OpenDesktopW, OpenInputDesktop, SetThreadDesktop,
    UOI_NAME,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_UNAWARE, SetThreadDpiAwarenessContext};
use windows_sys::Win32::UI::Input::Ime::{ImmAssociateContext, ImmDisableIME};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, ReleaseCapture, SetActiveWindow, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT,
    TrackMouseEvent,
};
use windows_sys::Win32::UI::Input::{
    GetCurrentInputMessageSource, IMDT_UNAVAILABLE, INPUT_MESSAGE_SOURCE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;
mod menu;
#[cfg(any(test, feature = "testing"))]
mod prompt_sound;

use super::{Error, Pump};

const STYLE: u32 = WS_OVERLAPPEDWINDOW;
const CLASS_STYLE: u32 = CS_HREDRAW | CS_VREDRAW | CS_BYTEALIGNWINDOW;
const INITIAL_SIZE: (u32, u32) = (640, 400);
const WM_MOUSELEAVE: u32 = 0x02a3;

/// Whether a standard handle reaches a console, file or pipe.
fn has_output(kind: STD_HANDLE) -> bool {
    use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_UNKNOWN, GetFileType};
    // SAFETY: the query borrows a process-owned standard handle. It does not
    // close or replace a redirected pipe supplied by the parent process.
    unsafe {
        let handle = GetStdHandle(kind);
        !handle.is_null()
            && handle != INVALID_HANDLE_VALUE
            && GetFileType(handle) != FILE_TYPE_UNKNOWN
    }
}

/// GUI builds create no console. Keep redirected handles, or attach the
/// existing parent console when started by a terminal.
pub fn attach_terminal() -> bool {
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    if has_output(STD_ERROR_HANDLE) || has_output(STD_OUTPUT_HANDLE) {
        return true;
    }
    // No inherited output: attach only to an existing console. Explorer has
    // none; this API never allocates a new console window.
    // SAFETY: attaching changes no handle this process owns.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) != 0 }
}

/// A double-clicked player has no console for its notices. They go to
/// `system35.log` in the save directory instead. Each run replaces the file;
/// a run that wrote nothing removes it again.
pub struct NoticeLog {
    path: std::path::PathBuf,
    file: ManuallyDrop<std::fs::File>,
    previous: HANDLE,
    created_directory: bool,
}

impl NoticeLog {
    pub const NAME: &str = "system35.log";

    pub fn open(directory: &std::path::Path) -> Option<Self> {
        use std::os::windows::io::AsRawHandle;
        #[cfg(feature = "testing")]
        let attached =
            std::env::var_os("SYSTEM35_TEST_NO_TERMINAL").is_none() && has_output(STD_ERROR_HANDLE);
        #[cfg(not(feature = "testing"))]
        let attached = has_output(STD_ERROR_HANDLE);
        if attached {
            return None;
        }
        let created_directory = !directory.exists();
        std::fs::create_dir_all(directory).ok()?;
        let path = directory.join(Self::NAME);
        let file = std::fs::File::create(&path).ok()?;
        // SAFETY: the file handle stays open while it is the standard error
        // handle; Drop restores the previous handle before closing it.
        let previous = unsafe { GetStdHandle(STD_ERROR_HANDLE) };
        // SAFETY: as above.
        if unsafe { SetStdHandle(STD_ERROR_HANDLE, file.as_raw_handle()) } == 0 {
            drop(file);
            let _ = std::fs::remove_file(&path);
            return None;
        }
        Some(Self {
            path,
            file: ManuallyDrop::new(file),
            previous,
            created_directory,
        })
    }
}

impl Drop for NoticeLog {
    fn drop(&mut self) {
        // A written log keeps receiving later output, such as a final error,
        // until the process exits.
        if self.file.metadata().map_or(true, |m| m.len() > 0) {
            return;
        }
        // SAFETY: the empty log stops being standard error before its handle
        // closes.
        unsafe {
            SetStdHandle(STD_ERROR_HANDLE, self.previous);
            ManuallyDrop::drop(&mut self.file);
        }
        let _ = std::fs::remove_file(&self.path);
        if self.created_directory
            && let Some(directory) = self.path.parent()
        {
            // Only an empty directory is removed.
            let _ = std::fs::remove_dir(directory);
        }
    }
}

pub fn show_error(message: &str) -> Result<(), Error> {
    #[cfg(not(any(test, feature = "testing")))]
    if std::env::var_os("SYSTEM35_TEST_DESKTOP").is_some() {
        return Err(Error::TestDesktop);
    }
    prepare_thread()?;
    let message = wide(&message.replace('\0', "\u{fffd}"));
    // SAFETY: both strings are terminated UTF-16 buffers, alive until the
    // modal dialog returns. The dialog has no borrowed owner window.
    let result = unsafe {
        MessageBoxW(
            null_mut(),
            message.as_ptr(),
            w!("System35-rs"),
            MB_OK | MB_ICONERROR,
        )
    };
    check(result, "MessageBoxW")
}

/// The same wrapping millisecond tick used by the runtime's clock and seed.
pub fn ticks() -> u32 {
    // SAFETY: GetTickCount has no pointer arguments or ownership requirements.
    unsafe { GetTickCount() }
}

pub fn local_time(time: std::time::SystemTime) -> Result<[u16; 6], Error> {
    let epoch = time
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| Error::FrameDimensions)?;
    let ticks = epoch
        .as_secs()
        .checked_add(11_644_473_600)
        .and_then(|n| n.checked_mul(10_000_000))
        .and_then(|n| n.checked_add(u64::from(epoch.subsec_nanos() / 100)))
        .ok_or(Error::FrameDimensions)?;
    let file = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut local = FILETIME::default();
    let mut system = SYSTEMTIME::default();
    // SAFETY: all pointers refer to live, correctly sized stack values. The
    // conversion APIs neither retain them nor change any system setting.
    unsafe {
        check(
            windows_sys::Win32::Storage::FileSystem::FileTimeToLocalFileTime(&file, &mut local),
            "FileTimeToLocalFileTime",
        )?;
        check(
            windows_sys::Win32::System::Time::FileTimeToSystemTime(&local, &mut system),
            "FileTimeToSystemTime",
        )?;
    }
    Ok([
        system.wYear,
        system.wMonth,
        system.wDay,
        system.wHour,
        system.wMinute,
        system.wSecond,
    ])
}

fn last_error(operation: &'static str) -> Error {
    Error::Win32 {
        operation,
        // SAFETY: GetLastError reads only this thread's Win32 error state.
        code: unsafe { GetLastError() },
    }
}

fn check(value: i32, operation: &'static str) -> Result<(), Error> {
    if value == 0 {
        Err(last_error(operation))
    } else {
        Ok(())
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn prepare_thread() -> Result<(), Error> {
    thread_local! {
        static READY: OnceCell<Result<(), Error>> = const { OnceCell::new() };
    }
    READY.with(|ready| {
        *ready.get_or_init(|| {
            #[cfg(any(test, feature = "testing"))]
            if let Some(name) = std::env::var_os("SYSTEM35_TEST_DESKTOP") {
                let name = name.to_str().ok_or(Error::TestDesktop)?;
                let input = input_desktop_name()?;
                if !valid_test_desktop(name, &input) {
                    return Err(Error::TestDesktop);
                }
                // Keep one shared handle alive. Closing the desktop currently
                // assigned to a GUI thread is not permitted by Win32.
                static DESKTOP: OnceLock<Result<(String, usize), Error>> = OnceLock::new();
                let (opened_name, desktop) = DESKTOP
                    .get_or_init(|| {
                        let encoded = wide(name);
                        // SAFETY: `encoded` is a NUL-terminated UTF-16 name that outlives
                        // the call. The returned handle is kept for the process lifetime.
                        let handle = unsafe { OpenDesktopW(encoded.as_ptr(), 0, 0, 0x01ff) };
                        if handle.is_null() {
                            Err(last_error("OpenDesktopW"))
                        } else {
                            Ok((name.to_owned(), handle as usize))
                        }
                    })
                    .as_ref()
                    .map_err(|error| *error)?;
                if opened_name != name {
                    return Err(Error::TestDesktop);
                }
                check(
                    // SAFETY: the handle came from OpenDesktopW above and is never
                    // closed. This thread has created no windows or hooks yet.
                    unsafe { SetThreadDesktop(*desktop as *mut c_void) },
                    "SetThreadDesktop",
                )?;
                prompt_sound::silence()?;
            }
            // SAFETY: thread id 0 selects the calling thread; no pointers are passed.
            check(unsafe { ImmDisableIME(0) }, "ImmDisableIME")?;
            // SAFETY: the predefined context handle is valid and the call only
            // changes this thread's DPI awareness.
            if unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_UNAWARE) }.is_null() {
                return Err(last_error("SetThreadDpiAwarenessContext"));
            }
            Ok(())
        })
    })
}

#[cfg(any(test, feature = "testing"))]
fn valid_test_desktop(name: &str, input: &str) -> bool {
    !name.is_empty()
        && name.len() <= 96
        && !name.eq_ignore_ascii_case("Default")
        && !name.eq_ignore_ascii_case(input)
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

#[cfg(any(test, feature = "testing"))]
fn input_desktop_name() -> Result<String, Error> {
    // SAFETY: the handle is opened for this query and closed on every path;
    // the writable UTF-16 array and its byte capacity match the API arguments.
    unsafe {
        let desktop = OpenInputDesktop(0, 0, 1);
        if desktop.is_null() {
            return Err(last_error("OpenInputDesktop"));
        }
        let mut name = [0u16; 256];
        let mut needed = 0;
        let success = GetUserObjectInformationW(
            desktop,
            UOI_NAME,
            name.as_mut_ptr().cast(),
            512,
            &mut needed,
        );
        let result = if success == 0 {
            Err(last_error("GetUserObjectInformationW"))
        } else {
            name.iter()
                .position(|&value| value == 0)
                .ok_or(Error::TestDesktop)
                .and_then(|end| String::from_utf16(&name[..end]).map_err(|_| Error::TestDesktop))
        };
        CloseDesktop(desktop);
        result
    }
}

struct Buffer {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    pixels: *mut u8,
    size: (u32, u32),
}

impl Buffer {
    fn new(size: (u32, u32)) -> Result<Self, Error> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.0 as i32,
                biHeight: -(size.1 as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..BITMAPINFOHEADER::default()
            },
            ..BITMAPINFO::default()
        };
        // The dimensions have been bounded before any GDI allocation.
        // SAFETY: Dimensions are bounded before allocation. Handles created here are released on failure; the selected bitmap and its writable DIB storage remain owned by Buffer until Drop.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return Err(last_error("CreateCompatibleDC"));
            }
            let mut pixels = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
            if bitmap.is_null() {
                let error = last_error("CreateDIBSection");
                DeleteDC(dc);
                return Err(error);
            }
            let previous = SelectObject(dc, bitmap);
            if previous.is_null() || previous as isize == -1 {
                let error = last_error("SelectObject");
                DeleteObject(bitmap);
                DeleteDC(dc);
                return Err(error);
            }
            Ok(Self {
                dc,
                bitmap,
                previous,
                pixels: pixels.cast(),
                size,
            })
        }
    }

    fn write(&mut self, size: (u32, u32), indices: &[u8], palette: &Palette) -> Result<(), Error> {
        if size != self.size || u64::from(size.0) * u64::from(size.1) != indices.len() as u64 {
            return Err(Error::FrameDimensions);
        }
        // Flush earlier BitBlt reads before writing the DIB's shared memory.
        // SAFETY: GdiFlush completes prior GDI reads of this exclusively owned DIB before Rust writes to its storage.
        check(unsafe { GdiFlush() }, "GdiFlush")?;
        let bytes = indices.len() * 4;
        // SAFETY: new allocated exactly size.width*size.height*4 writable bytes.
        // The checks above bind this length to that allocation. This exclusive
        // borrow and GdiFlush exclude concurrent Rust writes and GDI reads.
        let pixels = unsafe { std::slice::from_raw_parts_mut(self.pixels, bytes) };
        for (pixel, &index) in pixels.as_chunks_mut::<4>().0.iter_mut().zip(indices) {
            let [r, g, b] = palette[index as usize];
            pixel.copy_from_slice(&[b, g, r, 0]);
        }
        Ok(())
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        // SAFETY: Buffer exclusively owns these GDI handles. Restore the previous bitmap before deleting the owned bitmap and memory DC.
        unsafe {
            SelectObject(self.dc, self.previous);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

struct Events {
    ui: Option<menu::Ui>,
    handle: Cell<HWND>,
    active: Cell<bool>,
    client: Cell<(u32, u32)>,
    logical: Cell<(u32, u32)>,
    source: Cell<Rect>,
    position: Cell<(i32, i32)>,
    last_pointer: Cell<[u16; 2]>,
    inside: Cell<bool>,
    tracking_leave: Cell<bool>,
    buttons: Cell<u16>,
    keys: RefCell<[bool; 256]>,
    buffer: RefCell<Option<Buffer>>,
    capture_source: RefCell<Option<Frame>>,
    frozen: Cell<bool>,
    failure: Cell<Option<Error>>,
}

impl Default for Events {
    fn default() -> Self {
        Self {
            ui: None,
            handle: Cell::new(null_mut()),
            active: Cell::new(false),
            client: Cell::new(INITIAL_SIZE),
            logical: Cell::new(INITIAL_SIZE),
            source: Cell::new(Rect::new(0, 0, INITIAL_SIZE.0, INITIAL_SIZE.1)),
            position: Cell::new((0, 0)),
            last_pointer: Cell::new([0, 0]),
            inside: Cell::new(false),
            tracking_leave: Cell::new(false),
            buttons: Cell::new(0),
            keys: RefCell::new([false; 256]),
            buffer: RefCell::new(None),
            capture_source: RefCell::new(None),
            frozen: Cell::new(false),
            failure: Cell::new(None),
        }
    }
}

impl Events {
    fn clear_input(&self) {
        self.buttons.set(0);
        self.keys.borrow_mut().fill(false);
    }

    fn point(&self) -> Option<[u16; 2]> {
        let (x, y) = self.position.get();
        let (width, height) = self.client.get();
        let logical = self.logical.get();
        if self.inside.get() && x >= 0 && y >= 0 && (x as u32) < width && (y as u32) < height {
            Some([
                (u64::from(x as u32) * u64::from(logical.0) / u64::from(width)) as u16,
                (u64::from(y as u32) * u64::from(logical.1) / u64::from(height)) as u16,
            ])
        } else {
            None
        }
    }

    fn mouse_message(&self, hwnd: HWND, packed: LPARAM) {
        self.inside.set(true);
        self.position
            .set((packed as i16 as i32, (packed >> 16) as i16 as i32));
        if !self.tracking_leave.get() {
            // Application-posted messages carry their own coordinates but do
            // not move the system cursor. Only device input needs native leave
            // tracking against that cursor.
            let mut source = INPUT_MESSAGE_SOURCE::default();
            // SAFETY: `source` is a writable, correctly sized stack value that
            // the synchronous query does not retain.
            if unsafe { GetCurrentInputMessageSource(&mut source) } == 0
                || source.deviceType == IMDT_UNAVAILABLE
            {
                return;
            }
            let mut track = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            self.tracking_leave
                // SAFETY: `track` is initialized with its size and this live HWND;
                // TrackMouseEvent copies it and retains no pointer.
                .set(unsafe { TrackMouseEvent(&mut track) } != 0);
        }
    }
}

/// Owns one window and its GDI buffer on the thread that created them.
///
/// ```compile_fail
/// fn send<T: Send>() {}
/// send::<system35_desktop::Window>();
/// ```
pub struct Window {
    events: ManuallyDrop<Box<Events>>,
    _thread: PhantomData<Rc<()>>,
}

impl Window {
    pub fn new() -> Result<Self, Error> {
        Self::create(None)
    }

    pub fn with_ui(
        assets: system35_host::runtime::Ui,
        settings: system35_host::settings::Settings,
        directory: std::path::PathBuf,
    ) -> Result<Self, Error> {
        Self::create(Some(menu::Ui::new(assets, settings, directory)))
    }

    fn create(ui: Option<menu::Ui>) -> Result<Self, Error> {
        prepare_thread()?;
        let mut events = Box::<Events>::default();
        events.ui = ui;
        // Events remains at this address through WM_NCDESTROY, even if Window
        // moves. The !Send marker keeps all native calls on the GUI thread.
        // SAFETY: The boxed Events stays at a stable address through CreateWindowExW and every callback. Creation failure destroys its HWND before the box is dropped; success transfers the box to Window until WM_NCDESTROY.
        unsafe {
            let instance = GetModuleHandleW(null());
            if instance.is_null() {
                return Err(last_error("GetModuleHandleW"));
            }
            let class = WNDCLASSW {
                style: CLASS_STYLE,
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                hbrBackground: GetStockObject(NULL_BRUSH),
                lpszClassName: w!("ALICE-SOFT SYSTEM3.5"),
                ..WNDCLASSW::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(last_error("RegisterClassW"));
            }
            let handle = CreateWindowExW(
                0,
                class.lpszClassName,
                w!("System 3.5"),
                STYLE,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                INITIAL_SIZE.0 as i32,
                INITIAL_SIZE.1 as i32,
                null_mut(),
                null_mut(),
                instance,
                (&*events as *const Events).cast(),
            );
            if handle.is_null() {
                return Err(last_error("CreateWindowExW"));
            }
            ImmAssociateContext(handle, null_mut());
        }
        let window = Self {
            events: ManuallyDrop::new(events),
            _thread: PhantomData,
        };
        if let Some(ui) = &window.events.ui {
            ui.install(&window.events)?;
            let settings = ui.settings();
            if settings.fullscreen || settings.window_type == 2 {
                ui.mode(&window.events, if settings.fullscreen { 114 } else { 115 })?;
            }
        }
        resize_centered(window.handle()?, INITIAL_SIZE)?;
        // SAFETY: the HWND was just created on this thread and is owned by
        // `window`; both calls take no pointers.
        unsafe {
            ShowWindow(window.handle()?, SW_SHOW);
            UpdateWindow(window.handle()?);
        }
        window.failure()?;
        Ok(window)
    }

    pub fn take_font(&self) -> Option<String> {
        self.events.ui.as_ref().and_then(menu::Ui::take_font)
    }
    pub fn set_capture_source(&self, frame: Frame) {
        if self.events.ui.is_some() {
            *self.events.capture_source.borrow_mut() = Some(frame);
        }
    }
    /// Do not replace a settings file this run could not read.
    pub fn keep_settings_file(&self) {
        if let Some(ui) = &self.events.ui {
            ui.keep_settings_file();
        }
    }
    pub fn persistence_notice(&self, message: &str) {
        if let Some(ui) = &self.events.ui {
            ui.persistence_notice(message);
        } else {
            eprintln!("notice: {message}");
        }
    }
    /// Ask the native quit question synchronously on the owning GUI thread.
    pub fn request_close(&self) -> Result<bool, Error> {
        let handle = self.handle()?;
        // SAFETY: this Window owns the live HWND on the current thread. The
        // callback may destroy it, but the boxed Events outlives this call.
        unsafe {
            SendMessageW(handle, WM_CLOSE, 0, 0);
        }
        self.failure()?;
        Ok(self.events.handle.get().is_null())
    }
    fn remember_capture(&self, frame: &Frame) -> Result<(), Error> {
        if self.events.ui.is_none() {
            return Ok(());
        }
        let mut indices = Vec::new();
        indices
            .try_reserve_exact(frame.indices.len())
            .map_err(|_| Error::Win32 {
                operation: "capture source",
                code: ERROR_NOT_ENOUGH_MEMORY,
            })?;
        indices.extend_from_slice(&frame.indices);
        self.set_capture_source(Frame {
            width: frame.width,
            height: frame.height,
            indices,
            palette: frame.palette,
        });
        Ok(())
    }
    pub fn skip(&self) -> bool {
        self.events.ui.as_ref().is_some_and(|ui| ui.skip.get())
    }
    pub fn set_skip(&self, skip: bool) {
        if let Some(ui) = &self.events.ui {
            ui.skip.set(skip);
        }
    }
    pub fn cursor_steps(&self) -> Option<u16> {
        self.events.ui.as_ref().map_or(Some(8), |ui| {
            let s = ui.settings();
            s.auto_cursor.then_some(s.auto_cursor_count as u16)
        })
    }

    fn handle(&self) -> Result<HWND, Error> {
        let handle = self.events.handle.get();
        if handle.is_null() {
            Err(Error::Closed)
        } else {
            Ok(handle)
        }
    }

    fn failure(&self) -> Result<(), Error> {
        self.events.failure.take().map_or(Ok(()), Err)
    }

    /// Presents the displayed palette without interpolation. A new viewport
    /// size resizes and recenters the client; a user resize is retained.
    pub fn present(&self, frame: &Frame) -> Result<(), Error> {
        let handle = self.handle()?;
        self.events.frozen.set(false);
        if frame.width == 0
            || frame.height == 0
            || frame.width > MAX_SIDE
            || frame.height > MAX_SIDE
            || u64::from(frame.width) * u64::from(frame.height) > MAX_PIXELS as u64
            || u64::from(frame.width) * u64::from(frame.height) != frame.indices.len() as u64
        {
            return Err(Error::FrameDimensions);
        }
        let size = (frame.width, frame.height);
        self.remember_capture(frame)?;
        self.write_buffer(size, &frame.indices, &frame.palette)?;
        self.events.source.set(Rect::new(0, 0, size.0, size.1));
        if self.events.logical.replace(size) != size {
            resize_centered(handle, size)?;
        }
        // The callback borrows the finished buffer only after the write ends.
        check(
            // SAFETY: The HWND is live on its creating thread. The buffer borrow has ended before invalidation can dispatch paint, and WM_PAINT borrows the completed buffer.
            unsafe { InvalidateRect(handle, null(), 0) },
            "InvalidateRect",
        )?;
        // SAFETY: the HWND is live on this thread. Any WM_PAINT it dispatches
        // borrows only the completed buffer.
        check(unsafe { UpdateWindow(handle) }, "UpdateWindow")?;
        self.failure()
    }

    /// Mirror the whole surface DIB once, then submit each native dirty
    /// rectangle directly from it.
    pub fn present_surface_regions(
        &self,
        surface: &Surface,
        palette: &Palette,
        viewport: Rect,
        regions: &[Rect],
    ) -> Result<(), Error> {
        let size = (surface.width(), surface.allocated_height());
        let indices = surface.allocated_pixels();
        if size.0 == 0
            || size.1 == 0
            || size.0 > MAX_SIDE
            || size.1 > MAX_SIDE + 16
            || indices.len() as u64 != u64::from(size.0) * u64::from(size.1)
            || indices.len() > MAX_PIXELS
            || viewport.x < 0
            || viewport.y < 0
            || i64::from(viewport.x) + i64::from(viewport.width) > i64::from(size.0)
            || i64::from(viewport.y) + i64::from(viewport.height) > i64::from(size.1)
        {
            return Err(Error::FrameDimensions);
        }
        let handle = self.handle()?;
        self.events.frozen.set(false);
        if self.events.ui.is_some() {
            let indices = surface
                .region(viewport)
                .map_err(|_| Error::FrameDimensions)?;
            self.set_capture_source(Frame {
                width: viewport.width,
                height: viewport.height,
                indices,
                palette: *palette,
            });
        }
        self.write_buffer(size, indices, palette)?;
        self.events.source.set(viewport);
        self.set_viewport_size((viewport.width, viewport.height))?;
        // SAFETY: the HWND and source buffer remain owned on this GUI thread.
        // Each acquired client DC is released, including on a projection error.
        // StretchBlt reads the live DIB synchronously and the DC clips its output.
        unsafe {
            let dc = GetDC(handle);
            if dc.is_null() {
                return Err(last_error("GetDC"));
            }
            let result = (|| {
                SetStretchBltMode(dc, COLORONCOLOR);
                let buffer = self.events.buffer.borrow();
                let buffer = buffer.as_ref().ok_or(Error::FrameDimensions)?;
                for &region in regions {
                    let Some(blit) = system35_host::timing::dirty_blit(
                        viewport,
                        region,
                        self.events.client.get(),
                    )
                    .map_err(|_| Error::FrameDimensions)?
                    else {
                        continue;
                    };
                    let source = blit.source;
                    let destination = blit.destination;
                    let dimension = |n| i32::try_from(n).map_err(|_| Error::FrameDimensions);
                    check(
                        StretchBlt(
                            dc,
                            destination.x,
                            destination.y,
                            dimension(destination.width)?,
                            dimension(destination.height)?,
                            buffer.dc,
                            source.x,
                            source.y,
                            dimension(source.width)?,
                            dimension(source.height)?,
                            SRCCOPY,
                        ),
                        "StretchBlt",
                    )?;
                }
                Ok(())
            })();
            ReleaseDC(handle, dc);
            result
        }
    }

    /// Paint reads `events.source` from this buffer, so callers set the source
    /// only after the write has succeeded.
    fn write_buffer(
        &self,
        size: (u32, u32),
        indices: &[u8],
        palette: &Palette,
    ) -> Result<(), Error> {
        let mut buffer = self.events.buffer.borrow_mut();
        if buffer.as_ref().is_none_or(|buffer| buffer.size != size) {
            *buffer = None;
            *buffer = Some(Buffer::new(size)?);
        }
        buffer
            .as_mut()
            .ok_or(Error::FrameDimensions)?
            .write(size, indices, palette)
    }

    /// Drains this GUI thread's messages. False means this window was closed.
    pub fn pump(&self) -> Result<Pump, Error> {
        let mut message = MSG::default();
        let mut wait_exit = false;
        // SAFETY: MSG is writable for the synchronous peek. Dispatch may enter only our live window callback; Window retains its Events storage throughout this call.
        unsafe {
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                wait_exit |= message.wParam == 16;
                if message.message == WM_QUIT {
                    if let Ok(handle) = self.handle() {
                        DestroyWindow(handle);
                    }
                    break;
                }
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        self.failure()?;
        Ok(Pump {
            open: !self.events.handle.get().is_null(),
            wait_exit,
        })
    }

    /// Returns logical client coordinates and the native left/right bits.
    /// Outside the client, coordinates retain the last in-client answer.
    pub fn pointer(&self) -> [u16; 3] {
        let buttons = self.pointer_sample().map_or(0, |point| point[2]);
        let [x, y] = self.events.last_pointer.get();
        [x, y, buttons]
    }

    pub fn active(&self) -> bool {
        self.events.active.get() && !self.events.handle.get().is_null()
    }

    pub fn client_size(&self) -> (u32, u32) {
        self.events.client.get()
    }

    pub fn set_frozen(&self, frozen: bool) {
        self.events.frozen.set(frozen);
    }

    pub fn set_viewport_size(&self, size: (u32, u32)) -> Result<(), Error> {
        if size.0 == 0
            || size.1 == 0
            || size.0 > MAX_SIDE
            || size.1 > MAX_SIDE
            || u64::from(size.0) * u64::from(size.1) > MAX_PIXELS as u64
        {
            return Err(Error::FrameDimensions);
        }
        let handle = self.handle()?;
        if self.events.logical.replace(size) != size {
            resize_centered(handle, size)?;
        }
        Ok(())
    }

    pub fn cursor_position(&self) -> Result<(i32, i32), Error> {
        let handle = self.handle()?;
        let mut point = POINT::default();
        // SAFETY: handle belongs to this live Window; point is writable and
        // both synchronous calls retain no reference to it.
        unsafe {
            check(GetCursorPos(&mut point), "GetCursorPos")?;
            check(ScreenToClient(handle, &mut point), "ScreenToClient")?;
        }
        Ok((point.x, point.y))
    }

    /// A non-input desktop may reject SetCursorPos. Retain that native no-op.
    pub fn set_cursor_position(&self, point: (i32, i32)) -> Result<bool, Error> {
        let (x, y) = self.client_to_screen(point)?;
        // SAFETY: this call receives integral screen coordinates and retains
        // no pointers. A non-input desktop rejects cursor movement natively.
        Ok(unsafe { SetCursorPos(x, y) } != 0)
    }

    pub fn client_to_screen(&self, point: (i32, i32)) -> Result<(i32, i32), Error> {
        let handle = self.handle()?;
        let mut point = POINT {
            x: point.0,
            y: point.1,
        };
        // SAFETY: the HWND is live on this thread; point is a writable stack
        // value that the synchronous call does not retain.
        unsafe {
            check(ClientToScreen(handle, &mut point), "ClientToScreen")?;
            Ok((point.x, point.y))
        }
    }

    /// None means IM must retain its existing coordinates and result word.
    pub fn pointer_sample(&self) -> Option<[u16; 3]> {
        if !self.active() {
            return None;
        }
        let [x, y] = self.events.point()?;
        self.events.last_pointer.set([x, y]);
        Some([x, y, self.events.buttons.get()])
    }

    fn menu_position(&self) -> (i32, i32) {
        let mut point = self.events.position.get();
        if !self.events.inside.get() && !self.events.handle.get().is_null() {
            let mut cursor = POINT::default();
            // SAFETY: The live HWND and writable stack POINT are valid for both synchronous coordinate queries; neither call retains the pointer.
            unsafe {
                if GetCursorPos(&mut cursor) != 0
                    && ScreenToClient(self.events.handle.get(), &mut cursor) != 0
                {
                    point = (cursor.x, cursor.y);
                }
            }
        }
        point
    }

    /// Returns the unclipped signed client position in logical coordinates.
    pub fn menu_pointer(&self) -> [u16; 3] {
        let point = self.menu_position();
        let (width, height) = self.events.client.get();
        let logical = self.events.logical.get();
        let coordinate = |value, logical, client| {
            if client == 0 {
                0
            } else {
                (i64::from(value) * i64::from(logical) / i64::from(client)) as u16
            }
        };
        [
            coordinate(point.0, logical.0, width),
            coordinate(point.1, logical.1, height),
            if self.events.active.get() {
                self.events.buttons.get()
            } else {
                0
            },
        ]
    }

    /// Menus project their bounds into client pixels before hit testing.
    /// Coordinates are unscaled signed client positions in their low words.
    pub fn menu_client_pointer(&self) -> [u16; 3] {
        let point = self.menu_position();
        [
            point.0 as u16,
            point.1 as u16,
            if self.events.active.get() {
                self.events.buttons.get()
            } else {
                0
            },
        ]
    }

    /// Takes a nonblocking IK snapshot. The host implements the waits,
    /// confirm-release handling and repeat delay of modes 0 and 1.
    pub fn key(&self, mode: u16) -> u16 {
        if !self.events.active.get() || self.events.handle.get().is_null() {
            return 0;
        }
        let keys = self.events.keys.borrow();
        let mut value = 0;
        if matches!(mode, 0 | 1 | 3 | 6) {
            for (virtual_keys, bit) in [
                (&[0x26, 0x68][..], 1),
                (&[0x28, 0x62][..], 2),
                (&[0x25, 0x64][..], 4),
                (&[0x27, 0x66][..], 8),
                (&[0x0d][..], 16),
                (&[0x20][..], 32),
                (&[0x1b][..], 64),
                (&[0x09][..], 128),
            ] {
                if virtual_keys.iter().any(|&key| keys[key]) {
                    value |= bit;
                }
            }
        }
        if matches!(mode, 2 | 6) || matches!(mode, 0 | 1) && self.events.point().is_some() {
            value |= self.events.buttons.get();
        }
        value
    }

    /// Applies MT's title suffix to an already decoded scenario string.
    pub fn set_title(&self, title: &str) -> Result<(), Error> {
        let handle = self.handle()?;
        if title.contains('\0') {
            return Err(Error::TitleContainsNul);
        }
        let caption = wide(&format!("{title} - System 3.5"));
        check(
            // SAFETY: The live HWND receives a NUL-terminated UTF-16 buffer which remains alive through the synchronous call.
            unsafe { SetWindowTextW(handle, caption.as_ptr()) },
            "SetWindowTextW",
        )
    }

    /// Applies MT without replacing the ANSI code page used by the runtime.
    pub fn set_title_bytes(&self, title: &[u8]) -> Result<(), Error> {
        let handle = self.handle()?;
        if title.contains(&0) {
            return Err(Error::TitleContainsNul);
        }
        if title.len() > 242 {
            return Err(Error::TitleLength);
        }
        let mut caption = [0u8; 256];
        let suffix = b" - System 3.5";
        caption[..title.len()].copy_from_slice(title);
        caption[title.len()..title.len() + suffix.len()].copy_from_slice(suffix);
        check(
            // SAFETY: The bounded caption array includes a terminator and stays alive through the synchronous ANSI call on the live HWND.
            unsafe { SetWindowTextA(handle, caption.as_ptr()) },
            "SetWindowTextA",
        )
    }

    /// The three low words returned by ZZ3: desktop width, height and depth.
    pub fn desktop(&self) -> [u16; 3] {
        // SAFETY: RECT is writable and the desktop HWND is system-owned. Each successfully acquired DC is released before returning.
        unsafe {
            let desktop = GetDesktopWindow();
            let mut rect = RECT::default();
            GetClientRect(desktop, &mut rect);
            let dc = GetDC(desktop);
            let depth = if dc.is_null() {
                0
            } else {
                let depth = GetDeviceCaps(dc, BITSPIXEL as i32);
                ReleaseDC(desktop, dc);
                depth
            };
            [rect.right as u16, rect.bottom as u16, depth as u16]
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let handle = self.events.handle.get();
        // SAFETY: DestroyWindow runs on the creating thread. Only success (or an already closed HWND) permits freeing Events. Failure deliberately retains ManuallyDrop storage so GWLP_USERDATA never dangles.
        unsafe {
            if handle.is_null() || DestroyWindow(handle) != 0 {
                ManuallyDrop::drop(&mut self.events);
            }
            // If native destruction fails, retain the callback storage rather
            // than leave a live HWND referring to freed Rust memory.
        }
    }
}

fn resize_centered(handle: HWND, size: (u32, u32)) -> Result<(), Error> {
    // SAFETY: The caller retains the HWND on this GUI thread; all rectangle/point arguments are writable stack values. No buffer borrow is held during reentrant window messages.
    unsafe {
        let mut desktop = RECT::default();
        check(
            GetClientRect(GetDesktopWindow(), &mut desktop),
            "GetClientRect",
        )?;
        // The runtime makes two passes so the final placement uses the new
        // client dimensions and the actual nonclient borders (0x410822).
        for _ in 0..2 {
            let mut outer = RECT::default();
            let mut client = RECT::default();
            let mut origin = POINT::default();
            check(GetWindowRect(handle, &mut outer), "GetWindowRect")?;
            check(GetClientRect(handle, &mut client), "GetClientRect")?;
            check(ClientToScreen(handle, &mut origin), "ClientToScreen")?;
            let x = (desktop.right - client.right) / 2 - (origin.x - outer.left);
            let y = (desktop.bottom - client.bottom) / 2 - (origin.y - outer.top);
            let width = outer.right - outer.left - client.right + size.0 as i32;
            let height = outer.bottom - outer.top - client.bottom + size.1 as i32;
            check(MoveWindow(handle, x, y, width, height, 1), "MoveWindow")?;
        }
    }
    Ok(())
}

unsafe fn paint(handle: HWND, events: &Events) -> Result<(), Error> {
    let mut paint = PAINTSTRUCT::default();
    // SAFETY: The callback supplies a live HWND and Events. BeginPaint/EndPaint are paired even on failure; Buffer owns the selected source DC and bitmap for the entire synchronous blit.
    unsafe {
        let dc = BeginPaint(handle, &mut paint);
        let result = if dc.is_null() {
            Err(last_error("BeginPaint"))
        } else if events.frozen.get() {
            check(
                FillRect(dc, &paint.rcPaint, GetStockObject(BLACK_BRUSH) as HBRUSH),
                "FillRect",
            )
        } else if let Some(buffer) = events.buffer.borrow().as_ref() {
            let client = events.client.get();
            let source = events.source.get();
            if client.0 == 0 || client.1 == 0 {
                Ok(())
            } else {
                SetStretchBltMode(dc, COLORONCOLOR);
                check(
                    StretchBlt(
                        dc,
                        0,
                        0,
                        client.0 as i32,
                        client.1 as i32,
                        buffer.dc,
                        source.x,
                        source.y,
                        source.width as i32,
                        source.height as i32,
                        SRCCOPY,
                    ),
                    "StretchBlt",
                )
            }
        } else {
            Ok(())
        };
        EndPaint(handle, &paint);
        result
    }
}

unsafe extern "system" fn window_proc(
    handle: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: WM_NCCREATE receives the Box<Events> pointer supplied to CreateWindowExW. GWLP_USERDATA remains valid until WM_NCDESTROY clears it. Window frees the box only after successful destruction; a failed DestroyWindow deliberately leaks it. Events is used only on this GUI thread.
    unsafe {
        if message == WM_NCCREATE {
            let create = &*(lparam as *const CREATESTRUCTW);
            let events = &*(create.lpCreateParams as *const Events);
            SetWindowLongPtrW(handle, GWLP_USERDATA, create.lpCreateParams as isize);
            events.handle.set(handle);
        }
        let pointer = GetWindowLongPtrW(handle, GWLP_USERDATA) as *const Events;
        if let Some(events) = pointer.as_ref() {
            match message {
                WM_PAINT => {
                    if let Err(error) = paint(handle, events) {
                        events.failure.set(Some(error));
                    }
                    return 0;
                }
                WM_ERASEBKGND => return 1,
                WM_SIZE => {
                    events
                        .client
                        .set((lparam as u16 as u32, (lparam >> 16) as u16 as u32));
                }
                WM_ACTIVATE => {
                    let active = wparam as u16 != WA_INACTIVE as u16;
                    events.active.set(active);
                    if !active {
                        events.clear_input();
                        if GetCapture() == handle {
                            ReleaseCapture();
                        }
                    }
                }
                WM_KILLFOCUS | WM_CANCELMODE => {
                    events.clear_input();
                    if GetCapture() == handle {
                        ReleaseCapture();
                    }
                }
                WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP if wparam < 256 => {
                    events.keys.borrow_mut()[wparam] =
                        matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN);
                }
                WM_MOUSEMOVE => {
                    if let Some(ui) = &events.ui
                        && let Err(error) = ui.mouse(events, lparam)
                    {
                        events.failure.set(Some(error));
                    }
                    events.mouse_message(handle, lparam);
                }
                WM_ACTIVATEAPP if wparam == 0 => {
                    if let Some(ui) = &events.ui
                        && let Err(error) = ui.deactivate(events)
                    {
                        events.failure.set(Some(error));
                    }
                }
                WM_MOUSELEAVE => {
                    events.inside.set(false);
                    events.tracking_leave.set(false);
                }
                WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
                    events.mouse_message(handle, lparam);
                    events.buttons.set(
                        events.buttons.get() | if message == WM_LBUTTONDOWN { 16 } else { 32 },
                    );
                    SetCapture(handle);
                    return 0;
                }
                WM_LBUTTONUP | WM_RBUTTONUP => {
                    events.mouse_message(handle, lparam);
                    events
                        .buttons
                        .set(events.buttons.get() & !if message == WM_LBUTTONUP { 16 } else { 32 });
                    if events.buttons.get() == 0 && GetCapture() == handle {
                        ReleaseCapture();
                    }
                    return 0;
                }
                WM_CAPTURECHANGED if lparam as HWND != handle => events.buttons.set(0),
                WM_SETCURSOR if lparam as u16 == HTCLIENT as u16 => {
                    SetCursor(LoadCursorW(null_mut(), IDC_ARROW));
                    return 1;
                }
                WM_CLOSE => {
                    if let Some(ui) = &events.ui
                        && !ui.close(events)
                    {
                        return 0;
                    }
                    if DestroyWindow(handle) == 0 {
                        events.failure.set(Some(last_error("DestroyWindow")));
                    }
                    return 0;
                }
                WM_COMMAND => {
                    if let Some(ui) = &events.ui {
                        if let Err(error) = ui.command(events, wparam as u16) {
                            events.failure.set(Some(error));
                        }
                        return 0;
                    }
                }
                WM_DESTROY => {
                    if let Some(ui) = &events.ui {
                        ui.persist();
                    }
                }
                WM_NCDESTROY => {
                    events.clear_input();
                    events.active.set(false);
                    events.handle.set(null_mut());
                    SetWindowLongPtrW(handle, GWLP_USERDATA, 0);
                }
                _ => {}
            }
        }
        DefWindowProcW(handle, message, wparam, lparam)
    }
}

#[cfg(any(test, feature = "testing"))]
pub mod testing {
    use super::*;

    /// The HWND is valid only while its Window remains open on its GUI thread.
    pub fn window_handle(window: &Window) -> usize {
        window.events.handle.get() as usize
    }
    /// System prompt sounds intercepted inside this isolated test process.
    pub fn prompt_sound_count() -> usize {
        super::prompt_sound::count()
    }

    /// Answer only the launched child's Yes/No dialog on a validated hidden
    /// desktop. This never searches the user's input desktop.
    pub fn answer_quit(process: u32) -> Result<(), Error> {
        if std::env::var_os("SYSTEM35_TEST_DESKTOP").is_none() {
            return Err(Error::TestDesktop);
        }
        prepare_thread()?;
        // SAFETY: EnumWindows synchronously supplies live HWNDs from this
        // thread's hidden desktop. The callback retains no pointers/handles.
        unsafe {
            EnumWindows(Some(answer), process as LPARAM);
        }
        Ok(())
    }
    unsafe extern "system" fn answer(hwnd: HWND, process: LPARAM) -> i32 {
        // SAFETY: every HWND comes from the synchronous enumeration. Query
        // the exact child PID and dialog class before posting to its button.
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid != process as u32 {
                return 1;
            }
            let mut class = [0u16; 32];
            let len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
            if len != 6 || class[..6] != [35, 51, 50, 55, 55, 48] {
                return 1;
            }
            let owner = GetWindow(hwnd, GW_OWNER);
            let mut owner_pid = 0;
            GetWindowThreadProcessId(owner, &mut owner_pid);
            let yes = GetDlgItem(hwnd, IDYES);
            if owner_pid == pid && !yes.is_null() && !GetDlgItem(hwnd, IDNO).is_null() {
                PostMessageW(yes, BM_CLICK, 0, 0);
            }
        }
        1
    }
}

#[cfg(test)]
mod tests;
