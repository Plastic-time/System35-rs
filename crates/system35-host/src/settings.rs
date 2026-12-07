//! File equivalents of the native System35 registry settings.
use std::io;
use std::path::Path;

pub const FILE_NAME: &str = "system35.settings";
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub version: String,
    pub font_name: String,
    pub fullscreen: bool,
    pub auto_cursor: bool,
    pub auto_cursor_count: u32,
    pub fullscreen_size: (u32, u32),
    /// 1 resizable, 2 fixed; fullscreen preserves this windowed preference.
    pub window_type: u32,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            version: "1.00".into(),
            font_name: String::new(),
            fullscreen: false,
            auto_cursor: true,
            auto_cursor_count: 8,
            fullscreen_size: (640, 480),
            window_type: 1,
        }
    }
}
impl Settings {
    /// Each field stands alone, like a native registry value: a missing,
    /// unknown or invalid field keeps its default, and a later line wins.
    pub fn parse(text: &str) -> io::Result<Self> {
        if text.len() > 4096 {
            return Err(io::Error::other("settings file exceeds 4096 bytes"));
        }
        let mut settings = Self::default();
        for line in text.trim_start_matches('\u{feff}').lines() {
            let line = line.trim();
            if line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            let boolean = || match value {
                "0" => Some(false),
                "1" => Some(true),
                _ => None,
            };
            let size = |v: &str| {
                v.trim()
                    .parse::<u32>()
                    .ok()
                    .filter(|n| (1..=65535).contains(n))
            };
            match key.trim() {
                "Version" if value.len() < 512 => settings.version = value.into(),
                // LF_FACESIZE holds 31 UTF-16 units and a terminator.
                "FontName" if value.encode_utf16().count() < 32 && !value.contains('\0') => {
                    settings.font_name = value.into()
                }
                "FullScreen" => settings.fullscreen = boolean().unwrap_or(settings.fullscreen),
                "AutoCursorEnable" => {
                    settings.auto_cursor = boolean().unwrap_or(settings.auto_cursor)
                }
                "AutoCursorCount" => {
                    if let Some(n) = value.parse::<u32>().ok().filter(|n| (1..=1000).contains(n)) {
                        settings.auto_cursor_count = n;
                    }
                }
                "FullScreenSize" => {
                    if let Some((Some(w), Some(h))) =
                        value.split_once(',').map(|(w, h)| (size(w), size(h)))
                    {
                        settings.fullscreen_size = (w, h);
                    }
                }
                "WindowType" => {
                    if let Ok(n @ (1 | 2)) = value.parse::<u32>() {
                        settings.window_type = n;
                    }
                }
                _ => {}
            }
        }
        Ok(settings)
    }
    pub fn read(directory: &Path) -> io::Result<Self> {
        use std::io::Read;
        let file = match std::fs::File::open(directory.join(FILE_NAME)) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e),
        };
        let mut text = String::new();
        file.take(4097).read_to_string(&mut text)?;
        Self::parse(&text)
    }
    pub fn write(&self, directory: &Path) -> io::Result<()> {
        std::fs::create_dir_all(directory)?;
        std::fs::write(
            directory.join(FILE_NAME),
            format!(
                "Version={}\nFontName={}\nFullScreen={}\nAutoCursorEnable={}\nAutoCursorCount={}\nFullScreenSize={},{}\nWindowType={}\n",
                self.version,
                self.font_name,
                u8::from(self.fullscreen),
                u8::from(self.auto_cursor),
                self.auto_cursor_count,
                self.fullscreen_size.0,
                self.fullscreen_size.1,
                self.window_type
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maps_all_registry_fields_and_keeps_missing_defaults() {
        let s=Settings::parse("FontName=Japanese Gothic\nFullScreen=1\nAutoCursorEnable=0\nAutoCursorCount=16\nFullScreenSize=800,600\nWindowType=2\n").unwrap();
        assert_eq!(s.font_name, "Japanese Gothic");
        assert!(s.fullscreen);
        assert!(!s.auto_cursor);
        assert_eq!(s.auto_cursor_count, 16);
        assert_eq!(s.fullscreen_size, (800, 600));
        assert_eq!(s.window_type, 2);
        assert_eq!(s.version, "1.00");
        for text in [
            "FullScreen=2",
            "WindowType=0",
            "AutoCursorCount=0",
            "AutoCursorCount=4294967296",
            "FullScreenSize=0,400",
            "FontName=a\0b",
            "FontName=a face name longer than LF_FACESIZE",
            "FutureKey=1",
            "no separator",
        ] {
            let parsed = Settings::parse(&format!("{text}\nWindowType=2\n")).unwrap();
            let expected = Settings {
                window_type: 2,
                ..Settings::default()
            };
            assert_eq!(parsed, expected, "{text}");
        }
        assert!(
            !Settings::parse("FullScreen=1\nFullScreen=0")
                .unwrap()
                .fullscreen
        );
        assert_eq!(Settings::parse("").unwrap(), Settings::default());
        assert!(Settings::parse(&"#".repeat(4097)).is_err());
    }

    #[test]
    fn hand_edited_files_with_a_bom_spaces_and_comments_keep_every_field() {
        let s = Settings::parse(
            "\u{feff}FullScreen = 1 \r\n  # comment\r\n WindowType=2\r\nFullScreenSize= 800 , 600\r\n",
        )
        .unwrap();
        assert!(s.fullscreen);
        assert_eq!(s.window_type, 2);
        assert_eq!(s.fullscreen_size, (800, 600));
    }
}
