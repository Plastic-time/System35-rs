use super::*;
use std::path::PathBuf;
use system35_host::settings::Settings;
const DWLP_USER: i32 = (2 * std::mem::size_of::<isize>()) as i32;

pub(super) struct Ui {
    assets: system35_host::runtime::Ui,
    settings: RefCell<Settings>,
    directory: PathBuf,
    fonts: RefCell<Vec<Vec<u8>>>,
    font_changed: Cell<bool>,
    cancelled: Cell<u32>,
    staff_page: Cell<usize>,
    pub skip: Cell<bool>,
    notices: RefCell<Vec<String>>,
    keep_settings_file: Cell<bool>,
    icon: Cell<HICON>,
    background: Cell<HWND>,
}
impl Ui {
    pub fn new(assets: system35_host::runtime::Ui, settings: Settings, directory: PathBuf) -> Self {
        Self {
            assets,
            settings: RefCell::new(settings),
            directory,
            fonts: RefCell::new(Vec::new()),
            font_changed: Cell::new(false),
            cancelled: Cell::new(0),
            staff_page: Cell::new(0),
            skip: Cell::new(false),
            notices: RefCell::new(Vec::new()),
            keep_settings_file: Cell::new(false),
            icon: Cell::new(null_mut()),
            background: Cell::new(null_mut()),
        }
    }
    /// A settings file that could not be read is left for the player to fix.
    pub fn keep_settings_file(&self) {
        self.keep_settings_file.set(true);
    }
    pub fn persist(&self) {
        if self.keep_settings_file.get() {
            return;
        }
        if let Err(error) = self.settings.borrow().write(&self.directory) {
            self.persistence_notice(&format!("cannot save settings: {error}"));
        }
    }
    /// Report each kind of failure once: the text before the first colon.
    pub fn persistence_notice(&self, message: &str) {
        let kind = message.split(':').next().unwrap_or(message);
        let mut notices = self.notices.borrow_mut();
        if !notices.iter().any(|k| k == kind) {
            notices.push(kind.to_owned());
            eprintln!("notice: {message}");
        }
    }
    pub fn settings(&self) -> Settings {
        self.settings.borrow().clone()
    }
    pub fn take_font(&self) -> Option<String> {
        self.font_changed
            .replace(false)
            .then(|| self.settings.borrow().font_name.clone())
    }
    pub fn capture(&self, source: &RefCell<Option<Frame>>) {
        let result = {
            let source = source.borrow();
            source
                .as_ref()
                .ok_or_else(|| std::io::Error::other("image capture has no DIB"))
                .and_then(|f| f.capture_to(&self.directory))
        };
        let mut name = match result {
            Ok(name) => Some(name.into_bytes()),
            Err(error) => {
                eprintln!("notice: image capture failed: {error}");
                None
            }
        };
        if let Some(name) = &mut name {
            name.push(0);
        }
        self.capture_result(name.as_deref());
    }
    pub fn capture_result(&self, name: Option<&[u8]>) {
        let text = self.assets.capture_text(name.is_some());
        // SAFETY: the pinned text and optional terminated filename outlive the
        // synchronous dialog. The native image-export notice has no owner.
        unsafe {
            MessageBoxA(
                null_mut(),
                text.as_ptr(),
                name.map_or(null(), |n| n.as_ptr()),
                0x2040,
            );
        }
    }

    pub fn install(&self, events: &Events) -> Result<(), Error> {
        let hwnd = events.handle.get();
        let settings = self.settings();
        let data = self.assets.menu_template(if settings.fullscreen {
            114
        } else if settings.window_type == 2 {
            115
        } else {
            102
        });
        // SAFETY: the templates are aligned UTF-16 words from a pinned PE.
        // LoadMenuIndirectW copies them; SetMenu transfers menu ownership to
        // this thread's HWND. The previous detached menu is then destroyed.
        unsafe {
            let menu = LoadMenuIndirectW(data.as_ptr().cast());
            if menu.is_null() {
                return Err(last_error("LoadMenuIndirectW"));
            }
            let old = GetMenu(hwnd);
            if SetMenu(hwnd, menu) == 0 {
                DestroyMenu(menu);
                return Err(last_error("SetMenu"));
            }
            if !old.is_null() {
                DestroyMenu(old);
            }
            self.fonts.borrow_mut().clear();
            let dc = GetDC(hwnd);
            if !dc.is_null() {
                let mut fonts = Vec::new();
                let mut context = FontContext {
                    menu: GetSubMenu(GetSubMenu(menu, 0), 1),
                    fonts: &mut fonts,
                };
                EnumFontFamiliesA(
                    dc,
                    null(),
                    Some(font_callback),
                    (&mut context as *mut FontContext<'_>) as LPARAM,
                );
                ReleaseDC(hwnd, dc);
                *self.fonts.borrow_mut() = fonts;
            }
            if self.icon.get().is_null() {
                let mut bits = self.assets.icon().to_vec();
                let icon = CreateIconFromResourceEx(
                    bits.as_mut_ptr(),
                    bits.len() as u32,
                    1,
                    0x30000,
                    0,
                    0,
                    LR_DEFAULTCOLOR,
                );
                if icon.is_null() {
                    return Err(last_error("CreateIconFromResourceEx"));
                }
                self.icon.set(icon);
            }
            SendMessageW(
                hwnd,
                WM_SETICON,
                ICON_BIG as usize,
                self.icon.get() as LPARAM,
            );
            SendMessageW(
                hwnd,
                WM_SETICON,
                ICON_SMALL as usize,
                self.icon.get() as LPARAM,
            );
            DrawMenuBar(hwnd);
        }
        Ok(())
    }

    pub fn mode(&self, events: &Events, mode: u16) -> Result<(), Error> {
        {
            let mut settings = self.settings.borrow_mut();
            settings.fullscreen = mode == 114;
            if mode != 114 {
                settings.window_type = if mode == 115 { 2 } else { 1 };
            }
        }
        let style = match mode {
            114 => WS_POPUP,
            115 => 0x00cb0000,
            _ => STYLE,
        };
        let hwnd = events.handle.get();
        // SAFETY: only this owned HWND's style changes. No display mode,
        // registry, desktop-wide palette, cursor clip or system setting changes.
        unsafe {
            let background = self.background.replace(null_mut());
            if !background.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, 0);
                DestroyWindow(background);
            }
            SetLastError(0);
            let old = SetWindowLongPtrW(hwnd, GWL_STYLE, (style | WS_VISIBLE) as isize);
            if old == 0 && GetLastError() != 0 {
                return Err(last_error("SetWindowLongPtrW"));
            }
            check(
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
                ),
                "SetWindowPos",
            )?;
            if mode == 114 {
                let menu = GetMenu(hwnd);
                check(SetMenu(hwnd, null_mut()), "SetMenu")?;
                if !menu.is_null() {
                    DestroyMenu(menu);
                }
                let instance = GetModuleHandleW(null());
                let class = WNDCLASSW {
                    lpfnWndProc: Some(background_proc),
                    hInstance: instance,
                    hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                    hbrBackground: GetStockObject(BLACK_BRUSH) as HBRUSH,
                    lpszClassName: w!("S35FullScreenTest"),
                    ..WNDCLASSW::default()
                };
                if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                    return Err(last_error("RegisterClassW"));
                }
                let (w, h) = self.settings().fullscreen_size;
                let parent = CreateWindowExW(
                    0,
                    class.lpszClassName,
                    null(),
                    WS_POPUP,
                    0,
                    0,
                    w as i32,
                    h as i32,
                    null_mut(),
                    null_mut(),
                    instance,
                    null(),
                );
                if parent.is_null() {
                    return Err(last_error("CreateWindowExW"));
                }
                self.background.set(parent);
                SetWindowLongPtrW(parent, GWLP_USERDATA, hwnd as isize);
                ShowWindow(parent, SW_SHOWMAXIMIZED);
                UpdateWindow(parent);
                SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, parent as isize);
                ShowWindow(hwnd, SW_SHOW);
                SetActiveWindow(hwnd);
                SetFocus(hwnd);
            } else {
                self.install(events)?;
            }
        }
        resize_centered(hwnd, events.logical.get())?;
        // Save the mode just selected, so an exit without WM_DESTROY keeps it.
        self.persist();
        Ok(())
    }

    pub fn mouse(&self, events: &Events, point: LPARAM) -> Result<(), Error> {
        if !self.settings.borrow().fullscreen {
            return Ok(());
        }
        // SAFETY: the menu is attached to the owned window on this GUI
        // thread. Detaching transfers its ownership back before destruction.
        unsafe {
            let hwnd = events.handle.get();
            let menu = GetMenu(hwnd);
            if (point >> 16) as i16 == 0 {
                if menu.is_null() {
                    self.install(events)?;
                }
            } else if !menu.is_null() {
                check(SetMenu(hwnd, null_mut()), "SetMenu")?;
                DestroyMenu(menu);
            }
        }
        Ok(())
    }

    pub fn deactivate(&self, events: &Events) -> Result<(), Error> {
        let settings = self.settings();
        if settings.fullscreen {
            self.mode(events, if settings.window_type == 2 { 115 } else { 102 })?;
        }
        Ok(())
    }

    pub fn command(&self, events: &Events, id: u16) -> Result<(), Error> {
        let hwnd = events.handle.get();
        match id {
            0..=7 => {
                let n = [500u32, 750, 1000, 1250, 1500, 1600, 2000, 2500][usize::from(id)];
                let (w, h) = events.logical.get();
                resize_centered(hwnd, (w * n / 1000, h * n / 1000))?;
            }
            20 => self.capture(&events.capture_source),
            101 => self.skip.set(!self.skip.get()),
            102 | 114 | 115 => self.mode(events, id)?,
            112 => {
                // SAFETY: the scalar message is posted only to our HWND.
                check(
                    // SAFETY: the scalar message is posted to our live HWND.
                    unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) },
                    "PostMessageW",
                )?;
            }
            113 => {
                // SAFETY: both pinned ANSI strings are NUL terminated and
                // remain owned by Ui until this synchronous dialog returns.
                unsafe {
                    MessageBoxA(
                        hwnd,
                        self.assets.about().as_ptr(),
                        c"ALICE-SOFT SYSTEM3.5".as_ptr().cast(),
                        0x2040,
                    );
                }
            }
            444 => {
                // SAFETY: DWORD-aligned resource words and Ui outlive the
                // modal dialog. The callback borrows Ui through DWLP_USER.
                let result = unsafe {
                    DialogBoxIndirectParamA(
                        GetModuleHandleW(null()),
                        self.assets.staff_template().as_ptr().cast(),
                        hwnd,
                        Some(staff_callback),
                        self as *const Ui as LPARAM,
                    )
                };
                if result == -1 {
                    return Err(last_error("DialogBoxIndirectParamA"));
                }
            }
            501 | 503 | 504 => {
                let mut s = self.settings.borrow_mut();
                s.auto_cursor = true;
                s.auto_cursor_count = match id {
                    501 => 2,
                    503 => 8,
                    _ => 16,
                };
            }
            502 => self.settings.borrow_mut().auto_cursor = false,
            1100 => {
                self.settings.borrow_mut().font_name.clear();
                self.font_changed.set(true);
            }
            1101.. => {
                if let Some(face) = self.fonts.borrow().get(usize::from(id - 1101)) {
                    self.settings.borrow_mut().font_name = ansi(face)?;
                    self.font_changed.set(true);
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub fn close(&self, events: &Events) -> bool {
        let hwnd = events.handle.get();
        let mut caption = [0u8; 256];
        // SAFETY: the HWND is live and owned here; caption and the pinned
        // question remain valid until the synchronous MessageBoxA returns.
        let answer = unsafe {
            GetWindowTextA(hwnd, caption.as_mut_ptr(), caption.len() as i32);
            MessageBoxA(hwnd, self.assets.quit().as_ptr(), caption.as_ptr(), 0x2044)
        };
        if answer != IDNO {
            return true;
        }
        let count = self.cancelled.get().saturating_add(1);
        self.cancelled.set(count);
        if count == 2 {
            // SAFETY: this submenu belongs to the owned HWND; AppendMenuA
            // copies the NUL-terminated label from the pinned runtime.
            unsafe {
                let menu = GetSubMenu(GetMenu(hwnd), 2);
                if !menu.is_null() {
                    AppendMenuA(menu, MF_SEPARATOR, 0, null());
                    AppendMenuA(menu, MF_STRING, 444, self.assets.staff_label().as_ptr());
                }
            }
        }
        false
    }
}
impl Drop for Ui {
    fn drop(&mut self) {
        let background = self.background.get();
        if !background.is_null() {
            // SAFETY: this is the popup created and owned by Ui, after its
            // main window has already been destroyed by Window::drop.
            unsafe {
                DestroyWindow(background);
            }
        }
        let icon = self.icon.get();
        if !icon.is_null() {
            // SAFETY: the owning Window has been destroyed before Ui drops.
            // CreateIconFromResourceEx returned this unshared icon handle.
            unsafe {
                DestroyIcon(icon);
            }
        }
    }
}

struct FontContext<'a> {
    menu: HMENU,
    fonts: &'a mut Vec<Vec<u8>>,
}
unsafe extern "system" fn font_callback(
    font: *const LOGFONTA,
    _: *const TEXTMETRICA,
    _: u32,
    param: LPARAM,
) -> i32 {
    // SAFETY: EnumFontFamiliesA supplies a live LOGFONTA and the stack context
    // passed by install. Neither pointer is retained after the enumeration.
    unsafe {
        let context = &mut *(param as *mut FontContext<'_>);
        let font = &*font;
        if font.lfCharSet == 128 && font.lfFaceName[0] != b'@' as i8 && context.fonts.len() < 1024 {
            let end = font.lfFaceName.iter().position(|&b| b == 0).unwrap_or(31);
            let mut name: Vec<u8> = font.lfFaceName[..end].iter().map(|&b| b as u8).collect();
            name.push(0);
            AppendMenuA(
                context.menu,
                MF_STRING,
                1101 + context.fonts.len(),
                name.as_ptr(),
            );
            context.fonts.push(name);
        }
    }
    1
}
fn ansi(bytes: &[u8]) -> Result<String, Error> {
    use windows_sys::Win32::Globalization::{CP_ACP, MultiByteToWideChar};
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let mut wide = [0u16; 512];
    // SAFETY: bounded input and output slices match their supplied capacities;
    // the synchronous conversion retains neither pointer.
    let n = unsafe {
        MultiByteToWideChar(
            CP_ACP,
            0,
            bytes.as_ptr(),
            end as i32,
            wide.as_mut_ptr(),
            wide.len() as i32,
        )
    };
    if n == 0 {
        return Err(last_error("MultiByteToWideChar"));
    }
    String::from_utf16(&wide[..n as usize]).map_err(|_| Error::TitleContainsNul)
}
/// The black fullscreen background passes a close request, such as Alt+F4
/// while it is active, to the game window, which asks the quit question.
/// Native SYSTEM35 lets DefWindowProc destroy the background and with it the
/// owned game window, skipping that question.
unsafe extern "system" fn background_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: the user-data slot holds the game HWND stored when this
    // background was created; posting to a destroyed HWND only fails.
    unsafe {
        if message == WM_CLOSE {
            let game = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as HWND;
            if !game.is_null() {
                PostMessageW(game, WM_CLOSE, 0, 0);
            }
            return 0;
        }
        DefWindowProcW(hwnd, message, wparam, lparam)
    }
}
unsafe extern "system" fn staff_callback(
    hwnd: HWND,
    message: u32,
    _: WPARAM,
    param: LPARAM,
) -> isize {
    // SAFETY: DialogBoxIndirectParamA retains this Ui pointer only for the
    // modal call; it is stored in this dialog's private DWLP_USER slot.
    unsafe {
        if message == WM_INITDIALOG {
            SetWindowLongPtrW(hwnd, DWLP_USER, param);
        }
        let ui = GetWindowLongPtrW(hwnd, DWLP_USER) as *const Ui;
        if ui.is_null() {
            return 0;
        }
        let ui = &*ui;
        match message {
            WM_CLOSE => {
                EndDialog(hwnd, 0);
                1
            }
            WM_INITDIALOG | WM_COMMAND => {
                let page = ui.staff_page.get();
                if page >= ui.assets.staff_pages().len() {
                    ui.staff_page.set(0);
                    EndDialog(hwnd, 0);
                } else {
                    SetDlgItemTextA(hwnd, 444, ui.assets.staff_pages()[page].as_ptr());
                    ui.staff_page.set(page + 1);
                }
                isize::from(message != WM_INITDIALOG)
            }
            _ => 0,
        }
    }
}
