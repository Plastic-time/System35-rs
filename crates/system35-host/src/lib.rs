//! Indexed drawing and platform text for the System 3.5 VM.

pub mod font;
pub mod audio_runtime;
pub mod input;
pub mod live;
pub mod music;
pub mod runtime;
mod scene;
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
