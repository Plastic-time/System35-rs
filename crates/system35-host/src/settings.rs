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
    pub fn parse(text: &str) -> io::Result<Self> {
        if text.len() > 4096 {
            return Err(io::Error::other("settings file exceeds 4096 bytes"));
        }
        let invalid = || io::Error::other("invalid System35 settings field");
        let mut settings = Self::default();
        let mut seen = std::collections::BTreeSet::new();
        for line in text
            .lines()
            .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        {
            let (key, value) = line.split_once('=').ok_or_else(invalid)?;
            if !seen.insert(key) {
                return Err(invalid());
            }
            let boolean = || match value {
                "0" => Ok(false),
                "1" => Ok(true),
                _ => Err(invalid()),
            };
            match key {
                "Version" if value.len() < 512 => settings.version = value.into(),
                "FontName" if value.len() <= 128 && !value.contains('\0') => {
                    settings.font_name = value.into()
                }
                "FullScreen" => settings.fullscreen = boolean()?,
                "AutoCursorEnable" => settings.auto_cursor = boolean()?,
                "AutoCursorCount" => {
                    let n = value.parse::<u32>().map_err(|_| invalid())?;
                    if n == 0 || n > 1000 {
                        return Err(invalid());
                    }
                    settings.auto_cursor_count = n;
                }
                "FullScreenSize" => {
                    let (w, h) = value.split_once(',').ok_or_else(invalid)?;
                    let w = w.parse::<u32>().map_err(|_| invalid())?;
                    let h = h.parse::<u32>().map_err(|_| invalid())?;
                    if !(1..=65535).contains(&w) || !(1..=65535).contains(&h) {
                        return Err(invalid());
                    }
                    settings.fullscreen_size = (w, h);
                }
                "WindowType" => {
                    settings.window_type = match value {
                        "1" => 1,
                        "2" => 2,
                        _ => return Err(invalid()),
                    }
                }
                _ => return Err(invalid()),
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
            "FullScreen=1\nFullScreen=0",
            "FontName=a\0b",
        ] {
            assert!(Settings::parse(text).is_err(), "{text}");
        }
        assert_eq!(Settings::parse("").unwrap(), Settings::default());
    }
}
