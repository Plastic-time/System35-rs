//! Bounded decoding of the indexed PMS images used by System 3.5.

use std::collections::TryReserveError;
use std::fmt;

/// The supported corpus's largest image width, checked before allocation.
pub const MAX_WIDTH: u32 = 640;
/// The supported corpus's largest image height, checked before allocation.
pub const MAX_HEIGHT: u32 = 400;
pub const MAX_PIXELS: usize = MAX_WIDTH as usize * MAX_HEIGHT as usize;

#[derive(Debug)]
pub enum Error {
    Truncated { offset: usize, needed: usize },
    Signature([u8; 2]),
    Version(u16),
    HeaderSize(u16),
    Depth(u8),
    UnsupportedFeatures,
    InvalidHeader(&'static str),
    Limit { width: u32, height: u32 },
    InvalidStream { offset: usize, reason: &'static str },
    Allocation(TryReserveError),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated { offset, needed } => {
                write!(f, "truncated PMS data at {offset:#x} (need {needed} bytes)")
            }
            Self::Signature(value) => write!(f, "unsupported image signature {value:02x?}"),
            Self::Version(value) => write!(f, "unsupported PMS version {value}"),
            Self::HeaderSize(value) => write!(f, "unsupported PMS header size {value}"),
            Self::Depth(value) => write!(f, "unsupported PMS pixel depth {value}"),
            Self::UnsupportedFeatures => write!(f, "unsupported PMS header features"),
            Self::InvalidHeader(reason) => write!(f, "invalid PMS header ({reason})"),
            Self::Limit { width, height } => write!(
                f,
                "PMS dimensions {width}x{height} exceed {MAX_WIDTH}x{MAX_HEIGHT}"
            ),
            Self::InvalidStream { offset, reason } => {
                write!(f, "invalid PMS stream at {offset:#x} ({reason})")
            }
            Self::Allocation(error) => write!(f, "cannot allocate PMS pixels ({error})"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Allocation(error) => Some(error),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rgb {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// Bit n enables loading the n-th group of sixteen palette entries.
    pub palette_mask: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexedImage {
    pub header: Header,
    /// Top-to-bottom rows without padding. Values match the native 8-bit path.
    pub pixels: Vec<u8>,
    /// All file entries in RGB order, including groups disabled by the mask.
    /// Applying reserved colours and transparency is the compositor's job.
    pub palette: [Rgb; 256],
}

/// Decode a version-one, eight-bit PMS image without changing its palette.
///
/// The 640x400 limit is a safety bound based on the supported image corpus;
/// it is not a limit enforced by the original executable. Other image formats
/// and unverified header features return typed errors.
pub fn decode(input: &[u8]) -> Result<IndexedImage, Error> {
    let signature = take(input, 0, 2)?;
    if signature != b"PM" {
        return Err(Error::Signature([signature[0], signature[1]]));
    }
    take(input, 0, 48)?;
    let version = word(input, 2);
    if version != 1 {
        return Err(Error::Version(version));
    }
    let header_size = word(input, 4);
    if header_size != 48 {
        return Err(Error::HeaderSize(header_size));
    }
    if input[6] != 8 {
        return Err(Error::Depth(input[6]));
    }
    if input[7..10] != [0; 3] || input[12..16] != [0; 4] || input[40..48] != [0; 8] {
        return Err(Error::UnsupportedFeatures);
    }
    let header = Header {
        x: dword(input, 16) as i32,
        y: dword(input, 20) as i32,
        width: dword(input, 24),
        height: dword(input, 28),
        palette_mask: word(input, 10),
    };
    if header.width == 0 || header.height == 0 {
        return Err(Error::InvalidHeader("empty image"));
    }
    if header.width > MAX_WIDTH || header.height > MAX_HEIGHT {
        return Err(Error::Limit {
            width: header.width,
            height: header.height,
        });
    }
    let pixel_offset = usize::try_from(dword(input, 32))
        .map_err(|_| Error::InvalidHeader("pixel offset is not addressable"))?;
    let palette_offset = usize::try_from(dword(input, 36))
        .map_err(|_| Error::InvalidHeader("palette offset is not addressable"))?;
    if pixel_offset < 48 || palette_offset < 48 {
        return Err(Error::InvalidHeader("image data overlaps the header"));
    }
    let palette_bytes = take(input, palette_offset, 768)?;
    // take() proves this addition addressable before it is used below.
    let palette_end = palette_offset + 768;
    let stream_end = if pixel_offset < palette_offset {
        palette_offset
    } else if pixel_offset >= palette_end {
        input.len()
    } else {
        return Err(Error::InvalidHeader("pixels overlap the palette"));
    };
    let stream = take(
        input,
        pixel_offset,
        stream_end
            .checked_sub(pixel_offset)
            .ok_or(Error::InvalidHeader("pixel offset is outside the file"))?,
    )?;
    let mut palette = [Rgb::default(); 256];
    for (colour, bytes) in palette.iter_mut().zip(palette_bytes.as_chunks::<3>().0) {
        *colour = Rgb {
            red: bytes[0],
            green: bytes[1],
            blue: bytes[2],
        };
    }
    let width = header.width as usize;
    let height = header.height as usize;
    let count = width * height;
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(count).map_err(Error::Allocation)?;
    pixels.resize(count, 0);
    let mut source = Stream {
        bytes: stream,
        cursor: 0,
        base: pixel_offset,
    };
    for y in 0..height {
        let row = y * width;
        let mut x = 0;
        while x < width {
            let offset = source.offset();
            let command = source.byte()?;
            if command < 0xf8 {
                pixels[row + x] = command;
                x += 1;
                continue;
            }
            if (0xf9..=0xfb).contains(&command) {
                // These entries in the native jump table consume no pixels.
                continue;
            }
            let argument = source.byte()?;
            if command == 0xf8 {
                pixels[row + x] = native_index(argument);
                x += 1;
                continue;
            }
            let count = usize::from(argument) + if command == 0xfd { 4 } else { 3 };
            let count = if command == 0xfc { 2 * count } else { count };
            if count > width - x {
                return Err(Error::InvalidStream {
                    offset,
                    reason: "run crosses a row boundary",
                });
            }
            let at = row + x;
            match command {
                0xff | 0xfe => {
                    let rows = if command == 0xff { 1 } else { 2 };
                    if y < rows {
                        return Err(Error::InvalidStream {
                            offset,
                            reason: "row copy precedes the first decoded row",
                        });
                    }
                    let start = at - rows * width;
                    pixels.copy_within(start..start + count, at);
                }
                0xfd => pixels[at..at + count].fill(native_index(source.byte()?)),
                // FC is the only remaining command after the cases above.
                _ => {
                    let first = native_index(source.byte()?);
                    let second = native_index(source.byte()?);
                    for pair in pixels[at..at + count].as_chunks_mut::<2>().0 {
                        pair.copy_from_slice(&[first, second]);
                    }
                }
            }
            x += count;
        }
    }
    Ok(IndexedImage {
        header,
        pixels,
        palette,
    })
}

fn native_index(value: u8) -> u8 {
    if value == 0xff { 0xf6 } else { value }
}

fn take(input: &[u8], offset: usize, needed: usize) -> Result<&[u8], Error> {
    offset
        .checked_add(needed)
        .and_then(|end| input.get(offset..end))
        .ok_or(Error::Truncated { offset, needed })
}

fn word(input: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([input[at], input[at + 1]])
}

fn dword(input: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([input[at], input[at + 1], input[at + 2], input[at + 3]])
}

struct Stream<'a> {
    bytes: &'a [u8],
    cursor: usize,
    base: usize,
}

impl Stream<'_> {
    fn offset(&self) -> usize {
        self.base + self.cursor
    }

    fn byte(&mut self) -> Result<u8, Error> {
        let value = self
            .bytes
            .get(self.cursor)
            .copied()
            .ok_or(Error::Truncated {
                offset: self.offset(),
                needed: 1,
            })?;
        self.cursor += 1;
        Ok(value)
    }
}
