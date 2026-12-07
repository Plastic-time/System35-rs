use super::*;
use std::sync::Mutex;
use windows_sys::Win32::Globalization::{CP_ACP, MultiByteToWideChar, WideCharToMultiByte};
use windows_sys::Win32::System::Threading::{GR_GDIOBJECTS, GetCurrentProcess, GetGuiResources};
use windows_sys::Win32::UI::Input::Ime::ImmGetContext;

#[test]
fn test_desktop_names_reject_the_input_desktop_without_a_project_prefix() {
    assert!(valid_test_desktop("isolated-tests-2", "Default"));
    assert!(valid_test_desktop("engine_test", "Interactive"));
    for name in [
        "",
        "Default",
        "DEFAULT",
        "Interactive",
        "interactive",
        "bad/name",
    ] {
        assert!(!valid_test_desktop(name, "Interactive"));
    }
}

#[test]
fn window_reports_wparam_sixteen_only_for_removed_messages() {
    on_hidden_desktop(|| {
        let window = Window::new().unwrap();
        window.pump().unwrap();
        for message in [WM_KEYDOWN, WM_CHAR, WM_MOUSEMOVE] {
            // SAFETY: the HWND belongs to this live Window on this GUI thread;
            // these messages have integral parameters and retain no pointers.
            unsafe { assert_ne!(PostMessageW(window.handle().unwrap(), message, 16, 0), 0) };
            let events = window.pump().unwrap();
            assert!(events.open && events.wait_exit);
            assert!(!window.pump().unwrap().wait_exit);
        }
        send(&window, WM_CHAR, 16, (0, 0));
        assert!(!window.pump().unwrap().wait_exit);
    });
}

#[test]
fn window_buffer_rejects_mismatched_frames_before_borrowing_dib_memory() {
    on_hidden_desktop(|| {
        prepare_thread().unwrap();
        let mut buffer = Buffer::new((4, 4)).unwrap();
        let palette = [[0; 3]; 256];
        assert_eq!(
            buffer.write((1, 1), &[0], &palette),
            Err(Error::FrameDimensions)
        );
        assert_eq!(
            buffer.write((4, 4), &[0; 3], &palette),
            Err(Error::FrameDimensions)
        );
        buffer.write((4, 4), &[0; 16], &palette).unwrap();
    });
}

#[test]
fn window_frozen_white_frame_repaints_black_on_expose_and_viewport_resize() {
    on_hidden_desktop(|| {
        let window = Window::new().unwrap();
        let mut white = frame(160, 100);
        white.palette = [[255; 3]; 256];
        window.present(&white).unwrap();
        assert_eq!(pixel(&window, 0, 0), [255; 3]);
        window.set_frozen(true);
        assert_eq!(
            pixel(&window, 0, 0),
            [255; 3],
            "freezing alone does not submit black"
        );
        resize(&window, (180, 110));
        window.pump().unwrap();
        assert_eq!(pixel(&window, 0, 0), [0; 3]);
        window.set_viewport_size((196, 120)).unwrap();
        window.pump().unwrap();
        assert_eq!(client_size(&window), (196, 120));
        assert_eq!(pixel(&window, 195, 119), [0; 3]);
        window.present(&white).unwrap();
        assert_eq!(pixel(&window, 0, 0), [255; 3]);
    });
}

#[test]
fn window_partial_blits_keep_independent_rounding_at_noninteger_scale() {
    on_hidden_desktop(|| {
        let window = Window::new().unwrap();
        let mut base = frame(3, 3);
        base.indices.fill(0);
        base.palette = [[0; 3]; 256];
        base.palette[1] = [255, 0, 0];
        window.present(&base).unwrap();
        resize(&window, (181, 121));
        window.pump().unwrap();
        let mut surface = system35_host::Surface::new(5, 5).unwrap();
        surface.fill(Rect::new(2, 2, 1, 1), 1);
        window
            .present_surface_regions(
                &surface,
                &base.palette,
                Rect::new(1, 1, 3, 3),
                &[Rect::new(2, 2, 1, 1)],
            )
            .unwrap();
        assert_eq!(pixel(&window, 60, 40), [255, 0, 0]);
        assert_eq!(pixel(&window, 119, 79), [255, 0, 0]);
        assert_eq!(
            pixel(&window, 120, 80),
            [0; 3],
            "extent is floor(width*scale), not a full-frame resample"
        );
    });
}

fn on_hidden_desktop(test: impl FnOnce() + Send + 'static) {
    if std::env::var_os("SYSTEM35_TEST_DESKTOP").is_none() {
        eprintln!("SKIP: window tests require an isolated desktop (SYSTEM35_TEST_DESKTOP)");
        return;
    }
    static WINDOWS: Mutex<()> = Mutex::new(());
    let guard = WINDOWS.lock().unwrap_or_else(|error| error.into_inner());
    let result = std::thread::spawn(test).join();
    // The GUI thread must finish its native teardown before another test runs.
    drop(guard);
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

fn send(window: &Window, message: u32, value: usize, point: (i16, i16)) {
    let packed = u32::from(point.0 as u16) | u32::from(point.1 as u16) << 16;
    // SAFETY: SendMessageW delivers integral parameters to the live test HWND.
    unsafe { SendMessageW(window.handle().unwrap(), message, value, packed as isize) };
}

fn activate(window: &Window) {
    send(window, WM_ACTIVATE, WA_ACTIVE as usize, (0, 0));
}

fn client_size(window: &Window) -> (u32, u32) {
    let mut rect = RECT::default();
    // SAFETY: GetClientRect writes a stack RECT for the live test HWND.
    unsafe { assert_ne!(GetClientRect(window.handle().unwrap(), &mut rect), 0) };
    (rect.right as u32, rect.bottom as u32)
}

fn resize(window: &Window, size: (u32, u32)) {
    let mut client = RECT::default();
    let mut outer = RECT::default();
    // SAFETY: both rectangle queries write stack RECTs for the live test HWND.
    unsafe {
        let handle = window.handle().unwrap();
        assert_ne!(GetClientRect(handle, &mut client), 0);
        assert_ne!(GetWindowRect(handle, &mut outer), 0);
        assert_ne!(
            MoveWindow(
                handle,
                outer.left,
                outer.top,
                outer.right - outer.left - client.right + size.0 as i32,
                outer.bottom - outer.top - client.bottom + size.1 as i32,
                1,
            ),
            0
        );
    }
}

fn title(window: &Window) -> String {
    let mut text = [0u16; 256];
    // SAFETY: the stack buffer and its length are passed together; the call copies into it.
    let length = unsafe {
        GetWindowTextW(
            window.handle().unwrap(),
            text.as_mut_ptr(),
            text.len() as i32,
        )
    };
    String::from_utf16(&text[..length as usize]).unwrap()
}

fn frame(width: u32, height: u32) -> Frame {
    Frame {
        width,
        height,
        indices: (0..width * height).map(|n| (n % 7) as u8).collect(),
        palette: std::array::from_fn(|n| [(n as u8).wrapping_mul(31), n as u8, 255 - n as u8]),
    }
}

fn pixel(window: &Window, x: i32, y: i32) -> [u8; 3] {
    // SAFETY: the window DC is acquired and released in this block; GetPixel takes no pointers.
    unsafe {
        let handle = window.handle().unwrap();
        let dc = GetDC(handle);
        assert!(!dc.is_null());
        let pixel = GetPixel(dc, x, y);
        ReleaseDC(handle, dc);
        assert_ne!(pixel, CLR_INVALID);
        [pixel as u8, (pixel >> 8) as u8, (pixel >> 16) as u8]
    }
}

#[test]
fn window_geometry_title_close_and_thread_reuse() {
    on_hidden_desktop(|| {
        for _ in 0..2 {
            let window = Window::new().unwrap();
            assert_eq!(client_size(&window), INITIAL_SIZE);
            assert_eq!(title(&window), "System 3.5");
            let handle = window.handle().unwrap();
            // SAFETY: these queries take the live test HWND and return values; no pointers are passed.
            unsafe {
                assert!(ImmGetContext(handle).is_null());
                assert_eq!(GetWindowLongW(handle, GWL_STYLE) as u32 & STYLE, STYLE);
                assert_eq!(GetClassLongPtrW(handle, GCL_STYLE) as u32, CLASS_STYLE);
            }
            let mut class = [0u16; 64];
            // SAFETY: the stack buffer and its length are passed together; the call copies into it.
            let length = unsafe { GetClassNameW(handle, class.as_mut_ptr(), class.len() as i32) };
            assert_eq!(
                String::from_utf16(&class[..length as usize]).unwrap(),
                "ALICE-SOFT SYSTEM3.5"
            );
            let desktop = window.desktop();
            assert!(desktop[0] >= 640 && desktop[1] >= 400 && desktop[2] >= 8);
            let mut origin = POINT::default();
            // SAFETY: ClientToScreen writes a stack POINT for the live test HWND.
            unsafe { assert_ne!(ClientToScreen(handle, &mut origin), 0) };
            assert!((origin.x - (i32::from(desktop[0]) - 640) / 2).abs() <= 7);
            assert_eq!(origin.y, (i32::from(desktop[1]) - 400) / 2);
            window.set_title("Synthetic 日本語").unwrap();
            assert_eq!(title(&window), "Synthetic 日本語 - System 3.5");
            assert_eq!(window.set_title("bad\0title"), Err(Error::TitleContainsNul));
            assert_eq!(title(&window), "Synthetic 日本語 - System 3.5");
            window.set_title_bytes(b"Synthetic \x82\xa0").unwrap();
            let expected = b"Synthetic \x82\xa0 - System 3.5";
            let mut ansi = [0u8; 256];
            let mut round_trip = [0u8; 256];
            let mut unicode = [0u16; 256];
            // SAFETY: each conversion receives its stack buffers with their exact capacities.
            unsafe {
                let length = MultiByteToWideChar(
                    CP_ACP,
                    0,
                    expected.as_ptr(),
                    expected.len() as i32,
                    unicode.as_mut_ptr(),
                    unicode.len() as i32,
                );
                assert!(length > 0);
                assert_eq!(
                    title(&window),
                    String::from_utf16(&unicode[..length as usize]).unwrap()
                );
                let round_trip_length = WideCharToMultiByte(
                    CP_ACP,
                    0,
                    unicode.as_ptr(),
                    length,
                    round_trip.as_mut_ptr(),
                    round_trip.len() as i32,
                    null(),
                    null_mut(),
                );
                assert!(round_trip_length > 0);
                let length = GetWindowTextA(handle, ansi.as_mut_ptr(), ansi.len() as i32);
                assert_eq!(
                    &ansi[..length as usize],
                    &round_trip[..round_trip_length as usize]
                );
            }
            assert_eq!(
                window.set_title_bytes(b"bad\0title"),
                Err(Error::TitleContainsNul)
            );
            assert_eq!(
                window.set_title_bytes(&[b'x'; 243]),
                Err(Error::TitleLength)
            );
            window.set_title_bytes(&[b'x'; 242]).unwrap();
            assert_eq!(title(&window).len(), 255);
            assert!(window.pump().unwrap().open);
            // SAFETY: PostMessageW queues integral parameters for the live test HWND.
            unsafe { assert_ne!(PostMessageW(handle, WM_CLOSE, 0, 0), 0) };
            assert!(!window.pump().unwrap().open);
            assert!(!window.active());
            assert_eq!(testing::window_handle(&window), 0);
            assert_eq!(window.present(&frame(64, 40)), Err(Error::Closed));
        }
    });
}

#[test]
fn window_pixels_palette_repaint_and_resize() {
    on_hidden_desktop(|| {
        let window = Window::new().unwrap();
        let mut image = frame(128, 80);
        window.present(&image).unwrap();
        assert_eq!(client_size(&window), (128, 80));
        for (x, y) in [(0, 0), (1, 1), (17, 23), (127, 79)] {
            let index = image.indices[y as usize * 128 + x as usize];
            assert_eq!(pixel(&window, x, y), image.palette[index as usize]);
        }
        image.palette[0] = [49, 91, 137];
        window.present(&image).unwrap();
        assert_eq!(pixel(&window, 0, 0), [49, 91, 137]);
        resize(&window, (256, 160));
        window.present(&image).unwrap();
        assert_eq!(client_size(&window), (256, 160));
        for (x, y) in [(0, 0), (1, 1), (34, 46), (255, 159)] {
            let index = image.indices[(y / 2) as usize * 128 + (x / 2) as usize];
            assert_eq!(pixel(&window, x, y), image.palette[index as usize]);
        }
        let handle = window.handle().unwrap();
        // SAFETY: the window DC is acquired and released in this block; the RECT is a stack value.
        unsafe {
            let dc = GetDC(handle);
            let rect = RECT {
                left: 0,
                top: 0,
                right: 256,
                bottom: 160,
            };
            assert_ne!(FillRect(dc, &rect, GetStockObject(BLACK_BRUSH)), 0);
            ReleaseDC(handle, dc);
            assert_ne!(InvalidateRect(handle, null(), 0), 0);
        }
        assert!(window.pump().unwrap().open);
        assert_eq!(pixel(&window, 0, 0), [49, 91, 137]);
        resize(&window, (203, 173));
        window.present(&image).unwrap();
        assert_eq!(client_size(&window), (203, 173));
        window.present(&frame(160, 100)).unwrap();
        assert_eq!(client_size(&window), (160, 100));
        image.indices.pop();
        assert_eq!(window.present(&image), Err(Error::FrameDimensions));
        image.width = u32::MAX;
        assert_eq!(window.present(&image), Err(Error::FrameDimensions));
        image.width = 0;
        assert_eq!(window.present(&image), Err(Error::FrameDimensions));
        assert_eq!(client_size(&window), (160, 100));
    });
}

#[test]
fn window_pointer_capture_and_focus() {
    on_hidden_desktop(|| {
        let window = Window::new().unwrap();
        window.present(&frame(64, 40)).unwrap();
        activate(&window);
        assert!(window.active());
        for (size, logical) in [((128, 80), [33, 21, 0]), ((171, 113), [25, 15, 0])] {
            resize(&window, size);
            assert_eq!(window.client_size(), size);
            assert_eq!(client_size(&window), size);
            send(&window, WM_MOUSEMOVE, 0, (67, 43));
            assert_eq!(window.menu_client_pointer(), [67, 43, 0]);
            assert_eq!(window.menu_pointer(), logical);
            assert_eq!(window.pointer_sample(), Some(logical));
        }
        resize(&window, (128, 120));
        send(&window, WM_MOUSEMOVE, 0, (66, 63));
        assert_eq!(window.pointer(), [33, 21, 0]);
        assert_eq!(window.pointer_sample(), Some([33, 21, 0]));
        assert_eq!(window.menu_pointer(), [33, 21, 0]);
        send(&window, WM_LBUTTONDOWN, 0, (66, 63));
        assert_eq!(window.pointer(), [33, 21, 16]);
        // SAFETY: GetCapture only reads this thread's capture window.
        assert_eq!(unsafe { GetCapture() }, window.handle().unwrap());
        send(&window, WM_MOUSEMOVE, 0, (-2, 10));
        assert_eq!(window.pointer(), [33, 21, 0]);
        assert_eq!(window.pointer_sample(), None);
        assert_eq!(window.menu_client_pointer(), [(-2i16) as u16, 10, 16]);
        assert_eq!(window.menu_pointer(), [u16::MAX, 3, 16]);
        assert_eq!(window.key(2), 16);
        assert_eq!(window.key(0), 0);
        send(&window, WM_RBUTTONDOWN, 0, (66, 63));
        assert_eq!(window.pointer(), [33, 21, 48]);
        send(&window, WM_LBUTTONUP, 0, (66, 63));
        assert_eq!(window.pointer(), [33, 21, 32]);
        // SAFETY: GetCapture only reads this thread's capture window.
        assert_eq!(unsafe { GetCapture() }, window.handle().unwrap());
        send(&window, WM_RBUTTONUP, 0, (66, 63));
        // SAFETY: GetCapture only reads this thread's capture window.
        assert!(unsafe { GetCapture() }.is_null());
        send(&window, WM_LBUTTONDOWN, 0, (66, 63));
        send(&window, WM_CANCELMODE, 0, (0, 0));
        assert_eq!(window.key(6), 0);
        // SAFETY: GetCapture only reads this thread's capture window.
        assert!(unsafe { GetCapture() }.is_null());
        send(&window, WM_RBUTTONDOWN, 0, (66, 63));
        send(&window, WM_CAPTURECHANGED, 0, (0, 0));
        assert_eq!(window.pointer()[2], 0);
        send(&window, WM_LBUTTONDOWN, 0, (66, 63));
        send(&window, WM_ACTIVATE, WA_INACTIVE as usize, (0, 0));
        assert!(!window.active());
        assert_eq!(window.menu_client_pointer()[2], 0);
        assert_eq!(window.pointer()[2], 0);
        assert_eq!(window.pointer_sample(), None);
        assert_eq!(window.key(6), 0);
        // SAFETY: GetCapture only reads this thread's capture window.
        assert!(unsafe { GetCapture() }.is_null());
        activate(&window);
        // SAFETY: PostMessageW queues integral parameters for the live test HWND.
        unsafe {
            let handle = window.handle().unwrap();
            let point = 66 | 63 << 16;
            assert_ne!(PostMessageW(handle, WM_MOUSEMOVE, 0, point), 0);
        }
        assert!(window.pump().unwrap().open);
        assert_eq!(window.pointer_sample(), Some([33, 21, 0]));
        // SAFETY: PostMessageW queues integral parameters for the live test HWND.
        unsafe {
            assert_ne!(
                PostMessageW(window.handle().unwrap(), WM_LBUTTONDOWN, 0, 66 | 63 << 16),
                0
            );
        }
        assert!(window.pump().unwrap().open);
        assert_eq!(window.pointer_sample(), Some([33, 21, 16]));
    });
}

#[test]
fn window_keyboard_modes_use_local_messages() {
    on_hidden_desktop(|| {
        let window = Window::new().unwrap();
        activate(&window);
        for (virtual_key, expected) in [
            (0x26, 1),
            (0x68, 1),
            (0x28, 2),
            (0x62, 2),
            (0x25, 4),
            (0x64, 4),
            (0x27, 8),
            (0x66, 8),
            (0x0d, 16),
            (0x20, 32),
            (0x1b, 64),
            (0x09, 128),
        ] {
            send(&window, WM_KEYDOWN, virtual_key, (0, 0));
            assert_eq!(window.key(3), expected);
            assert_eq!(window.key(2), 0);
            assert_eq!(window.key(6), expected);
            send(&window, WM_KEYUP, virtual_key, (0, 0));
            assert_eq!(window.key(6), 0);
        }
        for key in [0x26, 0x28, 0x25, 0x27, 0x0d, 0x20, 0x1b, 0x09] {
            send(&window, WM_KEYDOWN, key, (0, 0));
        }
        assert_eq!(window.key(0), 255);
        assert_eq!(window.key(1), 255);
        assert_eq!(window.key(3), 255);
        assert_eq!(window.key(4), 0);
        send(&window, WM_KILLFOCUS, 0, (0, 0));
        assert_eq!(window.key(6), 0);
        send(&window, WM_LBUTTONDOWN, 0, (10, 10));
        assert_eq!(window.key(2), 16);
        assert_eq!(window.key(3), 0);
        assert_eq!(window.key(6), 16);
        send(&window, WM_KEYDOWN, 0x20, (0, 0));
        assert_eq!(window.key(6), 48);
        send(&window, WM_ACTIVATE, WA_INACTIVE as usize, (0, 0));
        assert_eq!(window.key(6), 0);
    });
}

#[test]
fn window_replaces_and_releases_gdi_buffers() {
    on_hidden_desktop(|| {
        // SAFETY: the pseudo handle of the current process needs no ownership.
        let count = || unsafe { GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) };
        {
            let window = Window::new().unwrap();
            window.present(&frame(64, 40)).unwrap();
        }
        let baseline = count();
        {
            let window = Window::new().unwrap();
            for size in [64, 80, 128, 64, 96, 80] {
                window.present(&frame(size, 40)).unwrap();
                assert_eq!(count(), baseline + 2, "one DC and one bitmap");
            }
        }
        assert_eq!(count(), baseline);
    });
}

fn ui_assets() -> Option<system35_host::runtime::Ui> {
    let Some(path) = std::env::var_os("SYSTEM35_RUNTIME") else {
        eprintln!("SKIP menus: SYSTEM35_RUNTIME is not set");
        return None;
    };
    Some(
        system35_host::runtime::assets(&std::fs::read(path).unwrap())
            .unwrap()
            .ui,
    )
}
struct UiDirectory(std::path::PathBuf);
impl UiDirectory {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "system35-menu-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for UiDirectory {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn original_menu_keeps_client_pixels_and_maps_all_settings_commands() {
    let Some(assets) = ui_assets() else {
        return;
    };
    on_hidden_desktop(move || {
        let directory = UiDirectory::new();
        {
            let window = Window::with_ui(
                assets,
                system35_host::settings::Settings::default(),
                directory.0.clone(),
            )
            .unwrap();
            window.pump().unwrap();
            assert_eq!(client_size(&window), (640, 400));
            // SAFETY: all queried menus belong to the live, owned HWND.
            unsafe {
                let menu = GetMenu(window.handle().unwrap());
                assert!(!menu.is_null());
                assert_eq!(GetMenuItemCount(menu), 4);
                assert_eq!(GetMenuState(menu, 1000, MF_BYCOMMAND), u32::MAX);
                assert_eq!(GetMenuState(menu, 444, MF_BYCOMMAND), u32::MAX);
            }
            window.present(&frame(640, 400)).unwrap();
            for (id, steps) in [(501, Some(2)), (504, Some(16)), (502, None), (503, Some(8))] {
                send(&window, WM_COMMAND, id, (0, 0));
                assert_eq!(window.cursor_steps(), steps);
            }
            send(&window, WM_COMMAND, 1, (0, 0));
            assert_eq!(client_size(&window), (480, 300));
            send(&window, WM_COMMAND, 2, (0, 0));
            assert_eq!(client_size(&window), (640, 400));
            send(&window, WM_COMMAND, 115, (0, 0));
            assert_eq!(client_size(&window), (640, 400));
            let saved = system35_host::settings::Settings::read(&directory.0).unwrap();
            assert_eq!(saved.window_type, 2, "the switch saves the new mode");
            // SAFETY: style reads borrow the owned HWND without retaining it.
            assert_eq!(
                // SAFETY: style reads borrow the owned HWND.
                unsafe { GetWindowLongPtrW(window.handle().unwrap(), GWL_STYLE) } as u32
                    & !WS_VISIBLE,
                0x04cb0000
            );
            send(&window, WM_COMMAND, 102, (0, 0));
            assert_eq!(client_size(&window), (640, 400));
            send(&window, WM_COMMAND, 114, (0, 0));
            // SAFETY: the menu/style queries borrow the owned popup HWND.
            unsafe {
                assert!(GetMenu(window.handle().unwrap()).is_null());
                assert_eq!(
                    GetWindowLongPtrW(window.handle().unwrap(), GWL_STYLE) as u32,
                    0x94000000
                );
            }
            assert_eq!(client_size(&window), (640, 400));
            send(&window, WM_MOUSEMOVE, 0, (1, 0));
            // SAFETY: fullscreen's temporary menu belongs to this HWND.
            assert!(!unsafe { GetMenu(window.handle().unwrap()) }.is_null());
            assert_eq!(client_size(&window), (640, 380));
            send(&window, WM_MOUSEMOVE, 0, (1, 100));
            assert_eq!(client_size(&window), (640, 400));
            send(&window, WM_ACTIVATEAPP, 0, (0, 0));
            assert_eq!(client_size(&window), (640, 400));
            send(&window, WM_COMMAND, 1100, (0, 0));
            assert_eq!(window.take_font(), Some(String::new()));
            assert_eq!(window.take_font(), None);
            send(&window, WM_COMMAND, 101, (0, 0));
            assert!(window.skip());
            window.set_skip(false);
            let helper = answer_dialog_owner(0, vec![IDOK]);
            send(&window, WM_COMMAND, 20, (0, 0));
            helper.join().unwrap();
            let bitmap = std::fs::read(directory.0.join("ALCG0000.BMP")).unwrap();
            assert_eq!(bitmap.len(), 257078);
            assert_eq!(&bitmap[..2], b"BM");
            assert_eq!(&bitmap[38..42], &72u32.to_le_bytes());
            let mut current = frame(640, 400);
            current.indices.fill(37);
            window.set_capture_source(current);
            window.set_frozen(true);
            let helper = answer_dialog_owner(0, vec![IDOK]);
            send(&window, WM_COMMAND, 20, (0, 0));
            helper.join().unwrap();
            let bitmap = std::fs::read(directory.0.join("ALCG0001.BMP")).unwrap();
            assert!(bitmap[1078..].iter().all(|b| *b == 37));
            send(&window, WM_COMMAND, 501, (0, 0));
            send(&window, WM_COMMAND, 115, (0, 0));
        }
        let settings = system35_host::settings::Settings::read(&directory.0).unwrap();
        assert_eq!(settings.auto_cursor_count, 2);
        assert!(settings.auto_cursor);
        assert_eq!(settings.window_type, 2);
        let reopened =
            Window::with_ui(ui_assets().unwrap(), settings, directory.0.clone()).unwrap();
        assert_eq!(reopened.cursor_steps(), Some(2));
        // SAFETY: the new HWND belongs to this test's joined GUI thread.
        let style = unsafe { GetWindowLongPtrW(reopened.handle().unwrap(), GWL_STYLE) };
        assert_eq!(style as u32 & !WS_VISIBLE, 0x04cb0000);
    });
}

struct DialogSearch {
    owner: usize,
    found: usize,
}
unsafe extern "system" fn owned_dialog(hwnd: HWND, param: LPARAM) -> i32 {
    // SAFETY: EnumThreadWindows supplies a live HWND and the writable stack
    // search passed by answer_dialog; neither pointer escapes the callback.
    unsafe {
        let search = &mut *(param as *mut DialogSearch);
        let mut name = [0u16; 32];
        let n = GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32);
        if GetWindow(hwnd, GW_OWNER) as usize == search.owner
            && name[..n.max(0) as usize] == [35, 51, 50, 55, 55, 48]
        {
            search.found = hwnd as usize;
            return 0;
        }
    }
    1
}
fn answer_dialog(window: &Window, ids: Vec<i32>) -> std::thread::JoinHandle<Vec<String>> {
    answer_dialog_owner(window.handle().unwrap() as usize, ids)
}
fn answer_dialog_owner(owner: usize, ids: Vec<i32>) -> std::thread::JoinHandle<Vec<String>> {
    // SAFETY: the thread id is only used to enumerate this test's GUI thread.
    let tid = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
    std::thread::spawn(move || {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut texts = Vec::new();
        let mut previous = String::new();
        for id in ids {
            loop {
                assert!(
                    std::time::Instant::now() < until,
                    "owned dialog did not appear or advance"
                );
                let mut search = DialogSearch { owner, found: 0 };
                // SAFETY: enumeration is limited to our known GUI thread;
                // search lives through the call and records no borrowed data.
                unsafe {
                    EnumThreadWindows(
                        tid,
                        Some(owned_dialog),
                        (&mut search as *mut DialogSearch) as LPARAM,
                    );
                }
                if search.found != 0 {
                    let hwnd = search.found as HWND;
                    let mut text = [0u16; 2048];
                    // SAFETY: the dialog and control are owned by this test;
                    // the writable UTF-16 array has the supplied capacity.
                    let n =
                        unsafe { GetDlgItemTextW(hwnd, 444, text.as_mut_ptr(), text.len() as i32) };
                    let text = String::from_utf16_lossy(&text[..n as usize]);
                    // EnumThreadWindows may see a dialog before Windows has
                    // created its child controls. Wait for the actual button.
                    // SAFETY: the HWND was found on this test's GUI thread.
                    let mut button = unsafe { GetDlgItem(hwnd, id) };
                    // A task-modal MessageBox can expose its sole OK button
                    // as IDCANCEL, including when it has an explicit owner.
                    if button.is_null() && id == IDOK {
                        // SAFETY: this is the same test-owned modal dialog.
                        button = unsafe { GetDlgItem(hwnd, IDCANCEL) };
                    }
                    if !button.is_null() && (id != 445 || text != previous) {
                        previous = text.clone();
                        texts.push(text);
                        // SAFETY: BM_CLICK is posted only to the identified
                        // child of our modal dialog, with scalar parameters.
                        unsafe {
                            assert_ne!(PostMessageW(button, BM_CLICK, 0, 0), 0);
                        }
                        break;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }
        texts
    })
}

#[test]
fn closing_the_fullscreen_background_asks_the_quit_question() {
    let Some(assets) = ui_assets() else {
        return;
    };
    on_hidden_desktop(move || {
        let directory = UiDirectory::new();
        let window = Window::with_ui(
            assets,
            system35_host::settings::Settings::default(),
            directory.0.clone(),
        )
        .unwrap();
        send(&window, WM_COMMAND, 114, (0, 0));
        let game = window.handle().unwrap();
        // SAFETY: the owner query borrows the test's live popup HWND.
        let background = unsafe { GetWindow(game, GW_OWNER) };
        assert!(!background.is_null());
        // Alt+F4 while the black background is the active window.
        let helper = answer_dialog(&window, vec![IDNO]);
        // SAFETY: the background belongs to this test's GUI thread.
        unsafe { SendMessageW(background, WM_SYSCOMMAND, SC_CLOSE as usize, 0) };
        let open = window.pump().unwrap().open;
        helper.join().unwrap();
        assert!(open);
        // SAFETY: liveness queries borrow the test's HWNDs.
        unsafe {
            assert_ne!(IsWindow(background), 0);
            assert_ne!(IsWindow(game), 0);
        }
        let helper = answer_dialog(&window, vec![IDYES]);
        // SAFETY: as above.
        unsafe { SendMessageW(background, WM_SYSCOMMAND, SC_CLOSE as usize, 0) };
        assert!(!window.pump().unwrap().open);
        helper.join().unwrap();
    });
}

#[test]
fn original_about_quit_confirmation_and_staff_easter_egg_are_modal() {
    let Some(assets) = ui_assets() else {
        return;
    };
    on_hidden_desktop(move || {
        let directory = UiDirectory::new();
        let window = Window::with_ui(
            assets,
            system35_host::settings::Settings::default(),
            directory.0.clone(),
        )
        .unwrap();
        let helper = answer_dialog(&window, vec![IDOK]);
        let sound_calls = testing::prompt_sound_count();
        send(&window, WM_COMMAND, 113, (0, 0));
        helper.join().unwrap();
        assert!(
            testing::prompt_sound_count() > sound_calls,
            "the actual MessageBox must pass through the silent import"
        );
        for _ in 0..2 {
            let helper = answer_dialog(&window, vec![IDNO]);
            assert!(!window.request_close().unwrap());
            helper.join().unwrap();
            assert!(window.pump().unwrap().open);
        }
        // SAFETY: the submenu query borrows only this test's owned HMENU.
        assert_ne!(
            // SAFETY: the submenu query borrows the test's live HWND/HMENU.
            unsafe { GetMenuState(GetMenu(window.handle().unwrap()), 444, MF_BYCOMMAND) },
            u32::MAX
        );
        let helper = answer_dialog(&window, vec![445; 5]);
        send(&window, WM_COMMAND, 444, (0, 0));
        let pages = helper.join().unwrap();
        assert_eq!(pages.len(), 5);
        assert!(pages.iter().all(|s| !s.is_empty()));
        assert!(pages.windows(2).all(|p| p[0] != p[1]));
        let helper = answer_dialog(&window, vec![IDYES]);
        assert!(window.request_close().unwrap());
        helper.join().unwrap();
        assert!(!window.pump().unwrap().open);
    });
}
