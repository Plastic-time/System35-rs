//! System 3.5 text drawn into an indexed surface with Windows GDI.

use std::fmt;

/// A failure to prepare or rasterize scenario text.
#[derive(Debug)]
pub enum Error {
    UnsupportedPlatform,
    InvalidSurface {
        width: u32,
        height: u32,
        length: usize,
    },
    InvalidSize(u16),
    MessageTooLong(usize),
    InvalidShiftJis {
        offset: usize,
    },
    UnsupportedGlyph(u16),
    FontUnavailable(String),
    FontSubstituted {
        requested: String,
        selected: String,
    },
    InvalidFontName,
    AllocationFailed,
    Gdi {
        operation: &'static str,
        code: u32,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedPlatform => {
                f.write_str("indexed text rasterization requires Windows GDI")
            }
            Self::InvalidSurface {
                width,
                height,
                length,
            } => write!(
                f,
                "invalid indexed text surface: {width}x{height}, {length} bytes (maximum 3200x800)"
            ),
            Self::InvalidSize(size) => write!(f, "invalid text size {size}; expected 1..=255"),
            Self::MessageTooLong(length) => {
                write!(f, "text has {length} bytes; the maximum is 255")
            }
            Self::InvalidShiftJis { offset } => {
                write!(
                    f,
                    "invalid or truncated Shift-JIS character at byte {offset}"
                )
            }
            Self::UnsupportedGlyph(code) => {
                write!(f, "custom bitmap glyph {code:04X} is not supported")
            }
            Self::FontUnavailable(face) => {
                write!(f, "Japanese GDI font is not installed: {face}")
            }
            Self::FontSubstituted {
                requested,
                selected,
            } => {
                write!(
                    f,
                    "GDI selected {selected} instead of the requested font {requested}"
                )
            }
            Self::InvalidFontName => f.write_str("GDI returned an invalid font name"),
            Self::AllocationFailed => f.write_str("could not allocate text glyphs"),
            Self::Gdi { operation, code } => {
                write!(f, "{operation} failed (Windows error {code})")
            }
        }
    }
}

impl std::error::Error for Error {}

/// The platform font selected with the engine's GDI parameters.
pub struct Font {
    #[cfg(windows)]
    inner: gdi::Font,
}

/// The Japanese proportional Gothic face used by the default setup.
pub const DEFAULT_FACE: &str = "MS PGothic";
/// Character heights the GDI renderer accepts for ZM, ZS and restored saves.
pub const SIZES: std::ops::RangeInclusive<u16> = 1..=255;

impl Font {
    /// Select the Japanese proportional Gothic face used by the default setup.
    pub fn new() -> Result<Self, Error> {
        Self::with_face(DEFAULT_FACE)
    }

    /// Select an installed Japanese font without allowing face substitution.
    pub fn with_face(face: &str) -> Result<Self, Error> {
        #[cfg(windows)]
        {
            Ok(Self {
                inner: gdi::Font::new(Some(face))?,
            })
        }
        #[cfg(not(windows))]
        {
            let _ = face;
            Err(Error::UnsupportedPlatform)
        }
    }

    /// Draw raw scenario bytes without changing the surface palette.
    ///
    /// Compact kana are expanded before drawing. ASCII characters become
    /// full-width spaces, and every character advances by `size` pixels.
    /// Coordinates are the text origin; any message-window inset belongs to
    /// the caller. Colour 255 requests logical palette entry 246. GDI may map
    /// equal RGB colors to the same destination index.
    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &mut self,
        pixels: &mut [u8],
        width: u32,
        height: u32,
        palette: &[[u8; 3]; 256],
        x: i32,
        y: i32,
        size: u16,
        color: u8,
        raw_sjis: &[u8],
    ) -> Result<(), Error> {
        #[cfg(windows)]
        {
            validate_surface(pixels, width, height, size)?;
            let glyphs = prepare_message(raw_sjis)?;
            self.inner
                .paint(pixels, width, height, palette, x, y, size, color, &glyphs)
        }
        #[cfg(not(windows))]
        {
            let _ = (pixels, width, height, palette, x, y, size, color, raw_sjis);
            Err(Error::UnsupportedPlatform)
        }
    }

    /// The actual face selected by GDI, as UTF-8.
    pub fn face(&self) -> &str {
        #[cfg(windows)]
        {
            self.inner.face()
        }
        #[cfg(not(windows))]
        {
            ""
        }
    }
}

/// Read the system palette entries retained by the engine at startup.
pub fn system_palette() -> Result<[[u8; 3]; 256], Error> {
    #[cfg(windows)]
    {
        gdi::system_palette()
    }
    #[cfg(not(windows))]
    {
        Err(Error::UnsupportedPlatform)
    }
}

#[cfg(any(windows, test))]
fn validate_surface(pixels: &[u8], width: u32, height: u32, size: u16) -> Result<(), Error> {
    if width == 0
        || width > 3200
        || height == 0
        || height > 800
        || pixels.len() != (u64::from(width) * u64::from(height)) as usize
    {
        return Err(Error::InvalidSurface {
            width,
            height,
            length: pixels.len(),
        });
    }
    if !SIZES.contains(&size) {
        return Err(Error::InvalidSize(size));
    }
    Ok(())
}

#[cfg(any(windows, test))]
fn prepare_message(raw: &[u8]) -> Result<Vec<[u8; 2]>, Error> {
    if raw.len() > 255 {
        return Err(Error::MessageTooLong(raw.len()));
    }
    let mut offset = 0;
    while offset < raw.len() {
        let first = raw[offset];
        if matches!(first, 1..=0x7f | 0xa0..=0xdf) {
            offset += 1;
            continue;
        }
        if !matches!(first, 0x81..=0x9f | 0xe0..=0xfc) {
            return Err(Error::InvalidShiftJis { offset });
        }
        let Some(&second) = raw.get(offset + 1) else {
            return Err(Error::InvalidShiftJis { offset });
        };
        if !matches!(second, 0x40..=0x7e | 0x80..=0xfc) {
            return Err(Error::InvalidShiftJis { offset });
        }
        let code = u16::from_be_bytes([first, second]);
        if matches!(code, 0xeb9f..=0xebfc | 0xec40..=0xec9d) {
            return Err(Error::UnsupportedGlyph(code));
        }
        offset += 2;
    }

    let expanded = system35_core::sco::expand_message(raw);
    let mut glyphs = Vec::new();
    glyphs
        .try_reserve_exact(raw.len())
        .map_err(|_| Error::AllocationFailed)?;
    let mut offset = 0;
    while offset < expanded.len() {
        if expanded[offset] < 0x80 {
            glyphs.push([0x81, 0x40]);
            offset += 1;
        } else {
            glyphs.push([expanded[offset], expanded[offset + 1]]);
            offset += 2;
        }
    }
    Ok(glyphs)
}

#[cfg(all(test, windows))]
fn font_or_skip<T>(font: Result<T, Error>, requested: &str) -> Option<T> {
    match font {
        Ok(font) => Some(font),
        Err(Error::FontUnavailable(face)) if face == requested => {
            eprintln!("SKIP: GDI font test requires installed Japanese font {requested}");
            None
        }
        Err(error) => panic!("could not initialize GDI font {requested}: {error}"),
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod gdi {
    use super::Error;
    use std::ffi::CString;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{GetLastError, LPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLR_INVALID, CreateCompatibleDC, CreateDIBSection,
        CreateFontA, CreateFontW, CreatePalette, DIB_PAL_COLORS, DeleteDC, DeleteObject,
        EnumFontFamiliesExW, GdiFlush, GetDC, GetSystemPaletteEntries, GetTextFaceW, HBITMAP, HDC,
        HFONT, HGDIOBJ, HPALETTE, LOGFONTW, LOGPALETTE, PALETTEENTRY, PC_NOCOLLAPSE, ReleaseDC,
        SHIFTJIS_CHARSET, SelectObject, SelectPalette, SetBkMode, SetTextColor, TEXTMETRICW,
        TRANSPARENT, TextOutA,
    };

    pub(super) struct Font {
        dc: HDC,
        font: HFONT,
        original_font: HGDIOBJ,
        requested_face: Option<String>,
        face: String,
        size: u16,
    }

    impl Font {
        pub(super) fn new(requested_face: Option<&str>) -> Result<Self, Error> {
            if let Some(face) = requested_face {
                wide_name(face)?;
            }
            // A memory DC does not create a window or acquire a screen DC.
            let dc = unsafe { CreateCompatibleDC(null_mut()) };
            if dc.is_null() {
                return Err(failed("CreateCompatibleDC"));
            }
            let mut font = Self {
                dc,
                font: null_mut(),
                original_font: null_mut(),
                requested_face: requested_face.map(str::to_owned),
                face: String::new(),
                size: 0,
            };
            font.select_size(16)?;
            Ok(font)
        }

        pub(super) fn face(&self) -> &str {
            &self.face
        }

        fn select_size(&mut self, size: u16) -> Result<(), Error> {
            if self.size == size {
                return Ok(());
            }
            let expected = self
                .requested_face
                .as_deref()
                .map(|face| {
                    installed_face(self.dc, face)?
                        .ok_or_else(|| Error::FontUnavailable(face.into()))
                })
                .transpose()?;
            let ansi = self
                .requested_face
                .as_deref()
                .filter(|face| face.is_ascii())
                .map(CString::new)
                .transpose()
                .map_err(|_| Error::InvalidFontName)?;
            let wide = self.requested_face.as_deref().map(wide_name).transpose()?;
            // 0x418074: negative height, half-cell width, weight 6 * 100,
            // SHIFTJIS_CHARSET, default output precision, clipping and quality.
            let next = unsafe {
                if ansi.is_some() || wide.is_none() {
                    CreateFontA(
                        -i32::from(size),
                        i32::from(size / 2),
                        0,
                        0,
                        600,
                        0,
                        0,
                        0,
                        u32::from(SHIFTJIS_CHARSET),
                        0,
                        0,
                        0,
                        0,
                        ansi.as_ref().map_or(null(), |face| face.as_ptr().cast()),
                    )
                } else {
                    CreateFontW(
                        -i32::from(size),
                        i32::from(size / 2),
                        0,
                        0,
                        600,
                        0,
                        0,
                        0,
                        u32::from(SHIFTJIS_CHARSET),
                        0,
                        0,
                        0,
                        0,
                        wide.as_ref().map_or(null(), |name| name.as_ptr()),
                    )
                }
            };
            if next.is_null() {
                return Err(failed(if ansi.is_some() || wide.is_none() {
                    "CreateFontA"
                } else {
                    "CreateFontW"
                }));
            }
            let previous = unsafe { SelectObject(self.dc, next) };
            if invalid_object(previous) {
                unsafe {
                    DeleteObject(next);
                }
                return Err(failed("SelectObject(font)"));
            }
            let result = selected_face(self.dc).and_then(|face| match expected {
                Some(expected) if !expected.eq_ignore_ascii_case(&face) => {
                    Err(Error::FontSubstituted {
                        requested: expected,
                        selected: face,
                    })
                }
                _ if installed_face(self.dc, &face)?.is_none() => Err(Error::FontUnavailable(face)),
                _ => Ok(face),
            });
            let face = match result {
                Ok(face) => face,
                Err(error) => {
                    unsafe {
                        SelectObject(self.dc, previous);
                        DeleteObject(next);
                    }
                    return Err(error);
                }
            };
            if self.original_font.is_null() {
                self.original_font = previous;
            }
            if !self.font.is_null() {
                unsafe {
                    DeleteObject(self.font);
                }
            }
            self.font = next;
            self.face = face;
            self.size = size;
            Ok(())
        }

        #[allow(clippy::too_many_arguments)]
        pub(super) fn paint(
            &mut self,
            pixels: &mut [u8],
            width: u32,
            height: u32,
            palette: &[[u8; 3]; 256],
            x: i32,
            y: i32,
            size: u16,
            color: u8,
            glyphs: &[[u8; 2]],
        ) -> Result<(), Error> {
            self.select_size(size)?;
            if glyphs.is_empty() {
                return Ok(());
            }
            let surface = Surface::new(self.dc, width, height, palette)?;
            surface.write(pixels, width, height)?;
            let color = if color == 255 { 246 } else { color };
            // PALETTEINDEX is 0x01000000 | index, as at 0x417FBC.
            if unsafe { SetTextColor(self.dc, 0x0100_0000 | u32::from(color)) } == CLR_INVALID {
                return Err(failed("SetTextColor"));
            }
            if unsafe { SetBkMode(self.dc, TRANSPARENT as i32) } == 0 {
                return Err(failed("SetBkMode"));
            }
            let mut pen_x = i64::from(x);
            for glyph in glyphs {
                if let Ok(pen_x) = i32::try_from(pen_x)
                    && unsafe { TextOutA(self.dc, pen_x, y, glyph.as_ptr(), 2) } == 0
                {
                    return Err(failed("TextOutA"));
                }
                pen_x += i64::from(size);
            }
            surface.read(pixels, width, height)
        }
    }

    impl Drop for Font {
        fn drop(&mut self) {
            unsafe {
                if !self.original_font.is_null() {
                    SelectObject(self.dc, self.original_font);
                }
                if !self.font.is_null() {
                    DeleteObject(self.font);
                }
                DeleteDC(self.dc);
            }
        }
    }

    #[repr(C)]
    struct Palette {
        version: u16,
        count: u16,
        entries: [PALETTEENTRY; 256],
    }

    #[repr(C)]
    struct IndexedBitmapInfo {
        header: BITMAPINFOHEADER,
        indices: [u16; 256],
    }

    struct Surface {
        dc: HDC,
        palette: HPALETTE,
        original_palette: HPALETTE,
        bitmap: HBITMAP,
        original_bitmap: HGDIOBJ,
        bits: *mut u8,
        stride: usize,
    }

    impl Surface {
        fn new(dc: HDC, width: u32, height: u32, colors: &[[u8; 3]; 256]) -> Result<Self, Error> {
            let mut surface = Self {
                dc,
                palette: null_mut(),
                original_palette: null_mut(),
                bitmap: null_mut(),
                original_bitmap: null_mut(),
                bits: null_mut(),
                stride: ((width + 7) & !7) as usize,
            };
            let palette = Palette {
                version: 0x300,
                count: 256,
                entries: std::array::from_fn(|index| PALETTEENTRY {
                    peRed: colors[index][0],
                    peGreen: colors[index][1],
                    peBlue: colors[index][2],
                    peFlags: if (10..=246).contains(&index) {
                        PC_NOCOLLAPSE as u8
                    } else {
                        0
                    },
                }),
            };
            surface.palette =
                unsafe { CreatePalette((&palette as *const Palette).cast::<LOGPALETTE>()) };
            if surface.palette.is_null() {
                return Err(failed("CreatePalette"));
            }
            surface.original_palette = unsafe { SelectPalette(dc, surface.palette, 0) };
            if surface.original_palette.is_null() {
                return Err(failed("SelectPalette"));
            }
            // 0x418C71 reserves sixteen additional rows and rounds the width to
            // eight pixels. The color table contains logical palette indices.
            let info = IndexedBitmapInfo {
                header: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: surface.stride as i32,
                    biHeight: -((height + 16) as i32),
                    biPlanes: 1,
                    biBitCount: 8,
                    biCompression: BI_RGB,
                    biSizeImage: (surface.stride * (height as usize + 16)) as u32,
                    ..Default::default()
                },
                indices: std::array::from_fn(|index| index as u16),
            };
            surface.bitmap = unsafe {
                CreateDIBSection(
                    dc,
                    (&info as *const IndexedBitmapInfo).cast::<BITMAPINFO>(),
                    DIB_PAL_COLORS,
                    (&mut surface.bits as *mut *mut u8).cast(),
                    null_mut(),
                    0,
                )
            };
            if surface.bitmap.is_null() || surface.bits.is_null() {
                return Err(failed("CreateDIBSection"));
            }
            surface.original_bitmap = unsafe { SelectObject(dc, surface.bitmap) };
            if invalid_object(surface.original_bitmap) {
                surface.original_bitmap = null_mut();
                return Err(failed("SelectObject(bitmap)"));
            }
            Ok(surface)
        }

        fn write(&self, pixels: &[u8], width: u32, height: u32) -> Result<(), Error> {
            flush()?;
            // The DIB allocation is stride * (height + 16) bytes. The public
            // surface validation bounds both dimensions before this point.
            for row in 0..height as usize {
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        pixels.as_ptr().add(row * width as usize),
                        self.bits.add(row * self.stride),
                        width as usize,
                    );
                }
            }
            Ok(())
        }

        fn read(&self, pixels: &mut [u8], width: u32, height: u32) -> Result<(), Error> {
            flush()?;
            for row in 0..height as usize {
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        self.bits.add(row * self.stride),
                        pixels.as_mut_ptr().add(row * width as usize),
                        width as usize,
                    );
                }
            }
            Ok(())
        }
    }

    impl Drop for Surface {
        fn drop(&mut self) {
            unsafe {
                GdiFlush();
                if !self.original_bitmap.is_null() {
                    SelectObject(self.dc, self.original_bitmap);
                }
                if !self.bitmap.is_null() {
                    DeleteObject(self.bitmap);
                }
                if !self.original_palette.is_null() {
                    SelectPalette(self.dc, self.original_palette, 0);
                }
                if !self.palette.is_null() {
                    DeleteObject(self.palette);
                }
            }
        }
    }

    fn selected_face(dc: HDC) -> Result<String, Error> {
        let mut name = [0_u16; 32];
        if unsafe { GetTextFaceW(dc, name.len() as i32, name.as_mut_ptr()) } == 0 {
            return Err(failed("GetTextFaceW"));
        }
        let end = name
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(name.len());
        String::from_utf16(&name[..end]).map_err(|_| Error::InvalidFontName)
    }

    fn wide_name(face: &str) -> Result<[u16; 32], Error> {
        let mut name = [0_u16; 32];
        let mut length = 0;
        for unit in face.encode_utf16() {
            if unit == 0 || length == name.len() - 1 {
                return Err(Error::InvalidFontName);
            }
            name[length] = unit;
            length += 1;
        }
        if length == 0 {
            return Err(Error::InvalidFontName);
        }
        Ok(name)
    }

    fn installed_face(dc: HDC, face: &str) -> Result<Option<String>, Error> {
        let query = LOGFONTW {
            lfCharSet: SHIFTJIS_CHARSET,
            lfFaceName: wide_name(face)?,
            ..Default::default()
        };
        let mut found: Option<[u16; 32]> = None;
        unsafe {
            EnumFontFamiliesExW(
                dc,
                &query,
                Some(found_face),
                (&mut found as *mut Option<[u16; 32]>) as LPARAM,
                0,
            );
        }
        found
            .map(|name| {
                let end = name
                    .iter()
                    .position(|&unit| unit == 0)
                    .unwrap_or(name.len());
                String::from_utf16(&name[..end]).map_err(|_| Error::InvalidFontName)
            })
            .transpose()
    }

    unsafe extern "system" fn found_face(
        font: *const LOGFONTW,
        _metrics: *const TEXTMETRICW,
        _kind: u32,
        context: LPARAM,
    ) -> i32 {
        // Enumeration is synchronous; both pointers remain valid here.
        unsafe {
            *(context as *mut Option<[u16; 32]>) = Some((*font).lfFaceName);
        }
        0
    }

    pub(super) fn system_palette() -> Result<[[u8; 3]; 256], Error> {
        let dc = unsafe { GetDC(null_mut()) };
        if dc.is_null() {
            return Err(failed("GetDC"));
        }
        let mut entries = [PALETTEENTRY::default(); 256];
        unsafe {
            // A true-color display may expose no system palette. Entries not
            // supplied by GDI remain zero, matching the initialized buffer.
            GetSystemPaletteEntries(dc, 0, 10, entries.as_mut_ptr());
            GetSystemPaletteEntries(dc, 246, 10, entries.as_mut_ptr().add(246));
        }
        if unsafe { ReleaseDC(null_mut(), dc) } == 0 {
            return Err(failed("ReleaseDC"));
        }
        let mut colors = entries.map(|entry| [entry.peRed, entry.peGreen, entry.peBlue]);
        colors[0] = [0, 0, 0];
        for index in [15, 246, 255] {
            colors[index] = [255, 255, 255];
        }
        Ok(colors)
    }

    fn invalid_object(object: HGDIOBJ) -> bool {
        object.is_null() || object as isize == -1
    }

    fn flush() -> Result<(), Error> {
        if unsafe { GdiFlush() } == 0 {
            Err(failed("GdiFlush"))
        } else {
            Ok(())
        }
    }

    fn failed(operation: &'static str) -> Error {
        Error::Gdi {
            operation,
            code: unsafe { GetLastError() },
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn palette_flags_keep_the_native_reserved_ranges() {
            struct Dc(HDC);
            impl Drop for Dc {
                fn drop(&mut self) {
                    unsafe {
                        DeleteDC(self.0);
                    }
                }
            }
            let dc = Dc(unsafe { CreateCompatibleDC(null_mut()) });
            assert!(!dc.0.is_null());
            let surface = Surface::new(dc.0, 8, 1, &[[0; 3]; 256]).unwrap();
            let mut entries = [PALETTEENTRY::default(); 256];
            assert_eq!(
                unsafe {
                    windows_sys::Win32::Graphics::Gdi::GetPaletteEntries(
                        surface.palette,
                        0,
                        256,
                        entries.as_mut_ptr(),
                    )
                },
                256
            );
            for (index, entry) in entries.iter().enumerate() {
                assert_eq!(
                    entry.peFlags,
                    if (10..=246).contains(&index) { 4 } else { 0 },
                    "index {index}"
                );
            }
            drop(surface);
            let mut colors = [[0; 3]; 256];
            for index in [15, 246, 255] {
                colors[index] = [255; 3];
            }
            let surface = Surface::new(dc.0, 8, 1, &colors).unwrap();
            let brush = unsafe { windows_sys::Win32::Graphics::Gdi::CreateSolidBrush(0x0100_00f6) };
            assert!(!brush.is_null());
            let rect = windows_sys::Win32::Foundation::RECT {
                left: 0,
                top: 0,
                right: 8,
                bottom: 1,
            };
            let filled = unsafe { windows_sys::Win32::Graphics::Gdi::FillRect(dc.0, &rect, brush) };
            unsafe {
                DeleteObject(brush);
            }
            assert_ne!(filled, 0);
            let mut pixels = [0; 8];
            surface.read(&mut pixels, 8, 1).unwrap();
            assert_eq!(pixels, [15; 8]);
        }

        #[test]
        fn missing_named_font_is_reported_before_gdi_can_substitute_it() {
            assert!(matches!(
                Font::new(Some("System35 absent test font")),
                Err(Error::FontUnavailable(_))
            ));
        }

        #[test]
        fn default_font_mapping_can_be_inspected_without_a_window() {
            let face = match Font::new(None) {
                Ok(font) => font.face().to_owned(),
                // This test only inspects the default mapping. A selected
                // family without Japanese support still has a valid face.
                Err(Error::FontUnavailable(face)) => face,
                Err(error) => panic!("could not inspect the default GDI font: {error}"),
            };
            println!("GDI null-face typeface: {face}");
            assert!(!face.is_empty());
        }

        #[test]
        fn localized_face_names_select_the_installed_family() {
            let face = "ＭＳ Ｐゴシック";
            let Some(font) = super::super::font_or_skip(Font::new(Some(face)), face) else {
                return;
            };
            println!("GDI localized typeface: {}", font.face());
            assert!(!font.face().is_empty());
        }

        #[test]
        fn invalid_font_names_are_rejected() {
            for face in ["", "MS\0PGothic", "12345678901234567890123456789012"] {
                assert!(matches!(Font::new(Some(face)), Err(Error::InvalidFontName)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_kana_and_ascii_follow_the_full_cell_character_path() {
        assert_eq!(
            prepare_message(&[b'A', 0xb1, 0xde, 0xdf]).unwrap(),
            [[0x81, 0x40], [0x82, 0xa0], [0x81, 0x40], [0x81, 0x40]]
        );
        assert_eq!(
            prepare_message(&[0x82, 0xa0, 0x82, 0xa2]).unwrap(),
            [[0x82, 0xa0], [0x82, 0xa2]]
        );
        assert_eq!(prepare_message(&[b'A'; 255]).unwrap().len(), 255);
        assert!(matches!(
            prepare_message(&[b'A'; 256]),
            Err(Error::MessageTooLong(256))
        ));
    }

    #[test]
    fn malformed_and_custom_characters_are_typed_errors() {
        for bytes in [&[0_u8][..], &[0x82], &[0x82, 0x7f], &[0x80], &[0xfd, 0x40]] {
            assert!(matches!(
                prepare_message(bytes),
                Err(Error::InvalidShiftJis { offset: 0 })
            ));
        }
        for bytes in [[0xeb, 0x9f], [0xeb, 0xfc], [0xec, 0x40], [0xec, 0x9d]] {
            assert!(matches!(
                prepare_message(&bytes),
                Err(Error::UnsupportedGlyph(_))
            ));
        }
    }

    #[test]
    fn surface_dimensions_and_font_size_are_bounded() {
        for (width, height, length) in [(0, 1, 0), (3201, 1, 3201), (1, 801, 801), (2, 2, 3)] {
            assert!(matches!(
                validate_surface(&vec![0; length], width, height, 16),
                Err(Error::InvalidSurface { .. })
            ));
        }
        for size in [0, 256, u16::MAX] {
            assert!(matches!(
                validate_surface(&[0], 1, 1, size),
                Err(Error::InvalidSize(_))
            ));
        }
        validate_surface(&vec![0; 3200 * 800], 3200, 800, 255).unwrap();
    }

    #[cfg(not(windows))]
    #[test]
    fn non_windows_rasterization_has_a_typed_error() {
        assert!(matches!(Font::new(), Err(Error::UnsupportedPlatform)));
    }

    #[cfg(windows)]
    fn palette() -> [[u8; 3]; 256] {
        std::array::from_fn(|index| {
            [
                index as u8,
                (index as u8).wrapping_mul(37),
                (index as u8).wrapping_mul(73),
            ]
        })
    }

    #[cfg(windows)]
    #[test]
    fn gdi_draws_exact_nonzero_indices_and_preserves_transparent_pixels() {
        let Some(mut font) = font_or_skip(Font::new(), "MS PGothic") else {
            return;
        };
        println!("GDI typeface: {}", font.face());
        assert!(!font.face().is_empty());
        let mut mask = vec![0; 64 * 48];
        font.paint(&mut mask, 64, 48, &palette(), 3, 4, 24, 197, &[0x82, 0xa0])
            .unwrap();
        assert!(mask.contains(&197));
        assert!(mask.iter().all(|&pixel| pixel == 0 || pixel == 197));

        let mut pixels: Vec<u8> = (0..64 * 48).map(|index| (index % 256) as u8).collect();
        let before = pixels.clone();
        font.paint(
            &mut pixels,
            64,
            48,
            &palette(),
            3,
            4,
            24,
            197,
            &[0x82, 0xa0],
        )
        .unwrap();
        for ((&actual, &original), &glyph) in pixels.iter().zip(&before).zip(&mask) {
            assert_eq!(actual, if glyph == 197 { 197 } else { original });
        }
        let mut special = vec![0; 64 * 48];
        font.paint(
            &mut special,
            64,
            48,
            &palette(),
            3,
            4,
            24,
            255,
            &[0x82, 0xa0],
        )
        .unwrap();
        assert!(special.contains(&246));
        assert!(special.iter().all(|&pixel| pixel == 0 || pixel == 246));
    }

    #[cfg(windows)]
    #[test]
    fn gdi_uses_full_cell_advances_and_ascii_spaces() {
        let Some(mut font) = font_or_skip(Font::new(), "MS PGothic") else {
            return;
        };
        let mut together = vec![113; 96 * 48];
        font.paint(
            &mut together,
            96,
            48,
            &palette(),
            2,
            3,
            24,
            37,
            &[0x82, 0xa0, b'A', 0x82, 0xa2],
        )
        .unwrap();
        let mut separate = vec![113; 96 * 48];
        font.paint(
            &mut separate,
            96,
            48,
            &palette(),
            2,
            3,
            24,
            37,
            &[0x82, 0xa0],
        )
        .unwrap();
        font.paint(
            &mut separate,
            96,
            48,
            &palette(),
            50,
            3,
            24,
            37,
            &[0x82, 0xa2],
        )
        .unwrap();
        assert_eq!(together, separate);
    }

    #[cfg(windows)]
    #[test]
    fn gdi_clips_negative_origins_and_unaligned_surface_widths() {
        let Some(mut font) = font_or_skip(Font::new(), "MS PGothic") else {
            return;
        };
        let mut full = vec![113; 64 * 48];
        font.paint(&mut full, 64, 48, &palette(), 2, 4, 24, 37, &[0x82, 0xa0])
            .unwrap();
        let mut clipped = vec![113; 17 * 13];
        font.paint(
            &mut clipped,
            17,
            13,
            &palette(),
            -3,
            -5,
            24,
            37,
            &[0x82, 0xa0],
        )
        .unwrap();
        for row in 0..13 {
            assert_eq!(
                &clipped[row * 17..(row + 1) * 17],
                &full[(row + 9) * 64 + 5..(row + 9) * 64 + 22]
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn rejected_text_preserves_the_callers_surface() {
        let Some(mut font) = font_or_skip(Font::new(), "MS PGothic") else {
            return;
        };
        let mut pixels = vec![113; 32 * 32];
        let before = pixels.clone();
        for raw in [&[0x82][..], &[0x82, 0x7f], &[0xeb, 0x9f]] {
            assert!(
                font.paint(&mut pixels, 32, 32, &palette(), 0, 0, 16, 37, raw)
                    .is_err()
            );
            assert_eq!(pixels, before);
        }
    }

    #[cfg(windows)]
    #[test]
    fn system_palette_preserves_only_reserved_entries_and_fixed_colors() {
        let colors = system_palette().unwrap();
        assert_eq!(colors[0], [0, 0, 0]);
        for index in [15, 246, 255] {
            assert_eq!(colors[index], [255, 255, 255]);
        }
        for (index, color) in colors.iter().enumerate().take(246).skip(10) {
            if index != 15 {
                assert_eq!(*color, [0, 0, 0]);
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn gdi_maps_repeated_palette_colors_to_the_first_matching_index() {
        let Some(mut font) = font_or_skip(Font::new(), "MS PGothic") else {
            return;
        };
        let mut colors = [[0; 3]; 256];
        for index in [15, 246, 255] {
            colors[index] = [255, 255, 255];
        }
        let mut pixels = vec![0; 64 * 48];
        font.paint(&mut pixels, 64, 48, &colors, 3, 4, 24, 255, &[0x82, 0xa0])
            .unwrap();
        assert!(pixels.contains(&15));
        assert!(pixels.iter().all(|&pixel| pixel == 0 || pixel == 15));
    }
}
