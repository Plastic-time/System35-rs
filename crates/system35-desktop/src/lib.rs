//! Window presentation and local input for the System 3.5 VM.

pub mod audio;

use std::fmt;
pub use system35_host::live::Pump;

#[cfg(windows)]
#[allow(unsafe_code)]
#[deny(clippy::undocumented_unsafe_blocks)]
mod windows;
#[cfg(all(windows, any(test, feature = "testing")))]
pub use windows::testing;
#[cfg(windows)]
pub use windows::{NoticeLog, Window, attach_terminal, local_time, show_error, ticks};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    WindowsOnly,
    Closed,
    FrameDimensions,
    TitleContainsNul,
    TitleLength,
    TestDesktop,
    Win32 { operation: &'static str, code: u32 },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WindowsOnly => f.write_str("desktop presentation requires Windows"),
            Self::Closed => f.write_str("the game window is closed"),
            Self::FrameDimensions => f.write_str("invalid window frame dimensions"),
            Self::TitleContainsNul => f.write_str("window title contains a NUL character"),
            Self::TitleLength => f.write_str("window title exceeds 242 bytes"),
            Self::TestDesktop => f.write_str("invalid or inconsistent SYSTEM35_TEST_DESKTOP"),
            Self::Win32 { operation, code: 0 } => write!(f, "{operation} failed"),
            Self::Win32 { operation, code } => write!(
                f,
                "{operation}: {}",
                std::io::Error::from_raw_os_error(*code as i32)
            ),
        }
    }
}

impl std::error::Error for Error {}

#[cfg(not(windows))]
mod unsupported {
    use std::marker::PhantomData;
    use std::rc::Rc;

    use super::Error;
    use system35_host::{Frame, Rect};

    pub fn attach_terminal() -> bool {
        true
    }
    /// Notices always reach standard error off Windows.
    pub struct NoticeLog;
    impl NoticeLog {
        pub fn open(_: &std::path::Path) -> Option<Self> {
            None
        }
    }
    pub fn show_error(_: &str) -> Result<(), Error> {
        Err(Error::WindowsOnly)
    }

    pub struct Window(PhantomData<Rc<()>>);

    impl Window {
        pub fn with_ui(
            _: system35_host::runtime::Ui,
            _: system35_host::settings::Settings,
            _: std::path::PathBuf,
        ) -> Result<Self, Error> {
            Err(Error::WindowsOnly)
        }
        pub fn take_font(&self) -> Option<String> {
            None
        }
        pub fn set_capture_source(&self, _: Frame) {}
        pub fn keep_settings_file(&self) {}
        pub fn persistence_notice(&self, message: &str) {
            eprintln!("notice: {message}");
        }
        pub fn request_close(&self) -> Result<bool, Error> {
            Err(Error::WindowsOnly)
        }
        pub fn skip(&self) -> bool {
            false
        }
        pub fn set_skip(&self, _: bool) {}
        pub fn cursor_steps(&self) -> Option<u16> {
            Some(8)
        }
        pub fn new() -> Result<Self, Error> {
            Err(Error::WindowsOnly)
        }

        pub fn present(&self, _: &Frame) -> Result<(), Error> {
            Err(Error::WindowsOnly)
        }

        pub fn present_surface_regions(
            &self,
            _: &system35_host::Surface,
            _: &system35_host::Palette,
            _: Rect,
            _: &[Rect],
        ) -> Result<(), Error> {
            Err(Error::WindowsOnly)
        }

        pub fn pump(&self) -> Result<super::Pump, Error> {
            Err(Error::WindowsOnly)
        }

        pub fn pointer(&self) -> [u16; 3] {
            [0; 3]
        }

        pub fn active(&self) -> bool {
            false
        }

        pub fn client_size(&self) -> (u32, u32) {
            (0, 0)
        }

        pub fn cursor_position(&self) -> Result<(i32, i32), Error> {
            Err(Error::WindowsOnly)
        }

        pub fn set_frozen(&self, _: bool) {}
        pub fn set_viewport_size(&self, _: (u32, u32)) -> Result<(), Error> {
            Err(Error::WindowsOnly)
        }
        pub fn set_cursor_position(&self, _: (i32, i32)) -> Result<bool, Error> {
            Err(Error::WindowsOnly)
        }
        pub fn client_to_screen(&self, _: (i32, i32)) -> Result<(i32, i32), Error> {
            Err(Error::WindowsOnly)
        }

        pub fn pointer_sample(&self) -> Option<[u16; 3]> {
            None
        }

        pub fn menu_pointer(&self) -> [u16; 3] {
            [0; 3]
        }

        pub fn menu_client_pointer(&self) -> [u16; 3] {
            [0; 3]
        }

        pub fn key(&self, _: u16) -> u16 {
            0
        }

        pub fn set_title(&self, _: &str) -> Result<(), Error> {
            Err(Error::WindowsOnly)
        }

        pub fn set_title_bytes(&self, _: &[u8]) -> Result<(), Error> {
            Err(Error::WindowsOnly)
        }

        pub fn desktop(&self) -> [u16; 3] {
            [0; 3]
        }
    }

    pub fn ticks() -> u32 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u32
    }
}

#[cfg(not(windows))]
pub use unsupported::{NoticeLog, Window, attach_terminal, show_error, ticks};

#[cfg(all(test, not(windows)))]
mod portable_tests {
    #[test]
    fn diagnostics_have_a_non_windows_entry_point() {
        assert!(super::attach_terminal());
        assert_eq!(
            super::show_error("startup error"),
            Err(super::Error::WindowsOnly)
        );
    }
}
