//! Indexed drawing and platform text for the System 3.5 VM.

pub mod audio_runtime;
pub mod font;
pub mod input;
pub mod live;
pub mod music;
pub mod runtime;
mod scene;
pub mod settings;
mod surface;
pub mod timing;

use std::fmt;
use std::io::Write;

pub use scene::{Palette, Scene, fade_step};
pub use surface::{MAX_PIXELS, MAX_SIDE, Rect, Surface};

#[derive(Debug)]
pub enum Error {
    Bounds(&'static str),
    Allocation,
    Unsupported(&'static str),
    Image(system35_core::image::Error),
    Font(font::Error),
    Png(png::EncodingError),
    Io(std::io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bounds(name) => write!(f, "invalid graphics {name}"),
            Self::Allocation => f.write_str("cannot allocate graphics storage"),
            Self::Unsupported(name) => write!(f, "unsupported graphics operation: {name}"),
            Self::Image(error) => error.fmt(f),
            Self::Font(error) => error.fmt(f),
            Self::Png(error) => error.fmt(f),
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

impl From<font::Error> for Error {
    fn from(error: font::Error) -> Self {
        Self::Font(error)
    }
}

impl From<system35_core::image::Error> for Error {
    fn from(error: system35_core::image::Error) -> Self {
        Self::Image(error)
    }
}

#[derive(Debug)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub indices: Vec<u8>,
    pub palette: Palette,
}

impl Frame {
    pub fn capture_to(&self, directory: &std::path::Path) -> std::io::Result<String> {
        use std::fs::{self, File, OpenOptions};
        fs::create_dir_all(directory)?;
        for index in 0..10000 {
            let name = format!("ALCG{index:04}.BMP");
            let path = directory.join(&name);
            let file = if index == 9999 {
                File::create(&path)
            } else {
                OpenOptions::new().write(true).create_new(true).open(&path)
            };
            match file {
                Ok(file) => {
                    self.write_bmp(file)
                        .map_err(|e| std::io::Error::other(e.to_string()))?;
                    return Ok(name);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(std::io::Error::other("image capture filename"))
    }
    /// 0x4196B9 writes bottom-up indexed rows without adding row padding.
    pub fn write_bmp(&self, mut out: impl Write) -> Result<(), Error> {
        if u64::from(self.width) * u64::from(self.height) != self.indices.len() as u64
            || self.width == 0
            || self.height == 0
            || self.indices.len() > u32::MAX as usize - 1078
        {
            return Err(Error::Bounds("BMP dimensions"));
        }
        let mut header = [0u8; 54];
        header[..2].copy_from_slice(b"BM");
        for (at, value) in [
            (2, self.indices.len() as u32 + 1078),
            (10, 1078),
            (14, 40),
            (18, self.width),
            (22, self.height),
            (34, self.indices.len() as u32),
            (38, 72),
            (42, 72),
            (46, 256),
            (50, 256),
        ] {
            header[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        header[26] = 1;
        header[28] = 8;
        out.write_all(&header).map_err(Error::Io)?;
        for color in self.palette {
            out.write_all(&[color[2], color[1], color[0], 0])
                .map_err(Error::Io)?;
        }
        for row in self.indices.chunks_exact(self.width as usize).rev() {
            out.write_all(row).map_err(Error::Io)?;
        }
        Ok(())
    }
    pub fn write_png(&self, out: impl Write) -> Result<(), Error> {
        if self.width == 0
            || self.height == 0
            || u64::from(self.width) * u64::from(self.height) != self.indices.len() as u64
        {
            return Err(Error::Bounds("frame dimensions"));
        }
        let mut encoder = png::Encoder::new(out, self.width, self.height);
        encoder.set_color(png::ColorType::Indexed);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_palette(self.palette.concat());
        let mut writer = encoder.write_header().map_err(Error::Png)?;
        writer.write_image_data(&self.indices).map_err(Error::Png)?;
        writer.finish().map_err(Error::Png)
    }
}
