//! Bounded ISO 9660 directories and seekable files in a CUE's MODE1 track.
//!
//! Primary identifiers remain bytes. The caller supplies their code page.
//! Joliet identifiers are UCS-2 big endian. Neither reader extracts files.

use crate::audio::cue::{CueSheet, TrackMode};
use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, Read, Seek, SeekFrom};

pub const BLOCK_BYTES: u64 = 2048;
pub const MAX_DEPTH: usize = 32;
pub const MAX_ENTRIES: usize = 65_536;
pub const MAX_DIRECTORY_BYTES: u64 = 16 * 1024 * 1024;
const MAX_DIRECTORY_TOTAL: u64 = 64 * 1024 * 1024;
const MAX_DESCRIPTORS: u64 = 64;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Cue(crate::audio::Error),
    Malformed(&'static str),
    Unsupported(&'static str),
    Bounds {
        offset: u64,
        length: u64,
        available: u64,
    },
    Limit(&'static str),
    Allocation,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => e.fmt(f),
            Self::Cue(e) => e.fmt(f),
            Self::Malformed(s) => write!(f, "malformed ISO 9660: {s}"),
            Self::Unsupported(s) => write!(f, "unsupported ISO 9660: {s}"),
            Self::Bounds {
                offset,
                length,
                available,
            } => write!(f, "ISO extent {offset}+{length} exceeds {available} bytes"),
            Self::Limit(s) => write!(f, "ISO 9660 limit: {s}"),
            Self::Allocation => f.write_str("cannot allocate ISO directory storage"),
        }
    }
}
impl std::error::Error for Error {}
impl From<io::Error> for Error {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}
impl From<crate::audio::Error> for Error {
    fn from(value: crate::audio::Error) -> Self {
        Self::Cue(value)
    }
}

fn range(offset: u64, length: u64, available: u64) -> Result<(), Error> {
    if offset > available || length > available - offset {
        return Err(Error::Bounds {
            offset,
            length,
            available,
        });
    }
    Ok(())
}

/// A validated physical track, excluding the following audio track.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    start: u64,
    sectors: u64,
    sector_bytes: u64,
    user_offset: u64,
}
impl Layout {
    pub fn from_cue(sheet: &CueSheet, number: u16, image_bytes: u64) -> Result<Self, Error> {
        let track = sheet.track(number)?;
        let (sector_bytes, user_offset) = match track.mode {
            TrackMode::Mode1Raw => (2352, 16),
            TrackMode::Mode1Cooked => (2048, 0),
            _ => {
                return Err(Error::Unsupported(
                    "expected MODE1/2352 or MODE1/2048 data track",
                ));
            }
        };
        if !image_bytes.is_multiple_of(sector_bytes) {
            return Err(Error::Malformed("partial physical sector"));
        }
        let total = image_bytes / sector_bytes;
        for other in sheet
            .tracks
            .iter()
            .filter(|t| t.file_index == track.file_index)
        {
            if other.indices.iter().any(|i| i.sector > total) {
                return Err(Error::Bounds {
                    offset: image_bytes,
                    length: sector_bytes,
                    available: image_bytes,
                });
            }
        }
        let start = track.index(1).ok_or(Error::Malformed("missing INDEX 01"))?;
        let end = sheet
            .tracks
            .iter()
            .find(|t| t.file_index == track.file_index && t.number > track.number)
            .and_then(|t| t.index(1))
            .unwrap_or(total);
        if start >= end {
            return Err(Error::Malformed("empty or reversed data track"));
        }
        Ok(Self {
            start: start * sector_bytes,
            sectors: end - start,
            sector_bytes,
            user_offset,
        })
    }
    pub fn byte_len(self) -> u64 {
        self.sectors * BLOCK_BYTES
    }
}

/// Maps logical 2048-byte blocks to raw or cooked physical sectors.
pub struct SectorReader<R> {
    reader: R,
    layout: Layout,
    position: u64,
}
impl<R: Read + Seek> SectorReader<R> {
    pub fn new(mut reader: R, layout: Layout) -> Result<Self, Error> {
        range(
            layout.start,
            layout.sectors * layout.sector_bytes,
            reader.seek(SeekFrom::End(0))?,
        )?;
        Ok(Self {
            reader,
            layout,
            position: 0,
        })
    }
}
impl<R: Read + Seek> Read for SectorReader<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = (buffer.len() as u64)
            .min(self.layout.byte_len() - self.position)
            .min(BLOCK_BYTES - self.position % BLOCK_BYTES) as usize;
        if count == 0 {
            return Ok(0);
        }
        let physical = self.layout.start
            + self.position / BLOCK_BYTES * self.layout.sector_bytes
            + self.layout.user_offset
            + self.position % BLOCK_BYTES;
        self.reader.seek(SeekFrom::Start(physical))?;
        let read = self.reader.read(&mut buffer[..count])?;
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "ISO image shortened during read",
            ));
        }
        self.position += read as u64;
        Ok(read)
    }
}
impl<R: Read + Seek> Seek for SectorReader<R> {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.position = seek_position(self.position, self.layout.byte_len(), from)?;
        Ok(self.position)
    }
}

/// A file view which cannot read a neighbouring extent.
pub struct FileReader<R> {
    reader: R,
    offset: u64,
    length: u64,
    position: u64,
}
impl<R: Read + Seek> FileReader<R> {
    pub fn new(mut reader: R, offset: u64, length: u64) -> Result<Self, Error> {
        range(offset, length, reader.seek(SeekFrom::End(0))?)?;
        reader.seek(SeekFrom::Start(offset))?;
        Ok(Self {
            reader,
            offset,
            length,
            position: 0,
        })
    }
}
impl<R: Read + Seek> Read for FileReader<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let count = (out.len() as u64).min(self.length - self.position) as usize;
        if count == 0 {
            return Ok(0);
        }
        let count = self.reader.read(&mut out[..count])?;
        if count == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "ISO file shortened during read",
            ));
        }
        self.position += count as u64;
        Ok(count)
    }
}
impl<R: Read + Seek> Seek for FileReader<R> {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let position = seek_position(self.position, self.length, from)?;
        self.reader.seek(SeekFrom::Start(self.offset + position))?;
        self.position = position;
        Ok(position)
    }
}
fn seek_position(position: u64, length: u64, from: SeekFrom) -> io::Result<u64> {
    let next = match from {
        SeekFrom::Start(v) => i128::from(v),
        SeekFrom::Current(v) => i128::from(position) + i128::from(v),
        SeekFrom::End(v) => i128::from(length) + i128::from(v),
    };
    if next < 0 || next > i128::from(length) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "seek outside ISO extent",
        ));
    }
    Ok(next as u64)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameEncoding {
    Primary,
    Joliet,
}

#[derive(Clone, Debug)]
pub struct Entry {
    /// The identifier, without a version suffix or trailing dot.
    pub name: Vec<u8>,
    /// The index of the containing directory in [`Image::entries`]; `None`
    /// in the root directory. Each entry keeps only its own name, so the
    /// parsed tree never grows beyond the identifiers it read.
    pub parent: Option<usize>,
    pub offset: u64,
    pub length: u64,
    pub directory: bool,
}

#[derive(Debug)]
pub struct Image {
    pub encoding: NameEncoding,
    pub entries: Vec<Entry>,
    pub volume_bytes: u64,
}

impl Image {
    /// The identifiers from the root down to entry `index`.
    pub fn path(&self, index: usize) -> Vec<&[u8]> {
        let mut path = Vec::new();
        let mut next = Some(index);
        while let Some(at) = next {
            let entry = &self.entries[at];
            path.push(entry.name.as_slice());
            next = entry.parent;
        }
        path.reverse();
        path
    }

    pub fn read(reader: &mut (impl Read + Seek)) -> Result<Self, Error> {
        let available = reader.seek(SeekFrom::End(0))?;
        let mut primary = None;
        let mut joliet = None;
        let mut terminated = false;
        for number in 16..16 + MAX_DESCRIPTORS {
            let mut block = [0; 2048];
            range(number * BLOCK_BYTES, BLOCK_BYTES, available)?;
            reader.seek(SeekFrom::Start(number * BLOCK_BYTES))?;
            reader.read_exact(&mut block)?;
            if &block[1..6] != b"CD001" || block[6] != 1 {
                return Err(Error::Malformed("volume descriptor signature or version"));
            }
            match block[0] {
                1 => {
                    if primary.as_ref().is_some_and(|old| old != &block) {
                        return Err(Error::Unsupported("different primary volume descriptors"));
                    }
                    primary = Some(block);
                }
                2 if matches!(&block[88..91], b"%/@" | b"%/C" | b"%/E") => {
                    if joliet
                        .as_ref()
                        .is_none_or(|old: &[u8; 2048]| old[90] < block[90])
                    {
                        joliet = Some(block);
                    }
                }
                255 => {
                    terminated = true;
                    break;
                }
                _ => {}
            }
        }
        if !terminated {
            return Err(Error::Limit("volume descriptors"));
        }
        let primary = primary.ok_or(Error::Malformed("missing primary volume descriptor"))?;
        let (descriptor, encoding) = match joliet {
            Some(block) => (block, NameEncoding::Joliet),
            None => (primary, NameEncoding::Primary),
        };
        if both16(&descriptor[128..132])? != 2048 {
            return Err(Error::Unsupported("logical block size"));
        }
        if both16(&descriptor[120..124])? != 1 || both16(&descriptor[124..128])? != 1 {
            return Err(Error::Unsupported("multi-volume set"));
        }
        let volume_bytes = u64::from(both32(&descriptor[80..88])?) * BLOCK_BYTES;
        range(0, volume_bytes, available)?;
        if volume_bytes < 18 * BLOCK_BYTES {
            return Err(Error::Malformed("short volume"));
        }
        let root = record(&descriptor[156..190], volume_bytes)?;
        if !root.directory || descriptor[188..190] != [1, 0] {
            return Err(Error::Malformed("root directory record"));
        }
        let mut image = Self {
            encoding,
            entries: Vec::new(),
            volume_bytes,
        };
        // (directory, its index in `entries`, its depth)
        let mut directories = vec![(root, None::<usize>, 0_usize)];
        // Directory extents never overlap, so the directory data read, the
        // entries in it and the depth are all bounded by the volume itself.
        let mut seen = BTreeMap::new();
        let mut total = 0_u64;
        while let Some((directory, parent, depth)) = directories.pop() {
            let end = directory.offset + directory.length;
            if seen
                .range(..end)
                .next_back()
                .is_some_and(|(_, last)| *last > directory.offset)
            {
                return Err(Error::Malformed("directory cycle or shared extent"));
            }
            seen.insert(directory.offset, end);
            if directory.length == 0 || !directory.length.is_multiple_of(BLOCK_BYTES) {
                return Err(Error::Malformed("directory size"));
            }
            if directory.length > MAX_DIRECTORY_BYTES {
                return Err(Error::Limit("directory bytes"));
            }
            total += directory.length;
            if total > MAX_DIRECTORY_TOTAL {
                return Err(Error::Limit("total directory bytes"));
            }
            let mut data = Vec::new();
            data.try_reserve_exact(directory.length as usize)
                .map_err(|_| Error::Allocation)?;
            data.resize(directory.length as usize, 0);
            reader.seek(SeekFrom::Start(directory.offset))?;
            reader.read_exact(&mut data)?;
            let mut at = 0;
            while at < data.len() {
                let size = usize::from(data[at]);
                if size == 0 {
                    at = (at / 2048 + 1) * 2048;
                    continue;
                }
                if size > 2048 - at % 2048 || size > data.len() - at {
                    return Err(Error::Malformed("directory record crosses a block"));
                }
                let raw = &data[at..at + size];
                let mut entry = record(raw, volume_bytes)?;
                at += size;
                let name = &raw[33..33 + usize::from(raw[32])];
                if matches!(name, [0] | [1]) {
                    continue;
                }
                let name = identifier(name, encoding)?;
                if image.entries.len() >= MAX_ENTRIES {
                    return Err(Error::Limit("directory entries"));
                }
                if depth + 1 > MAX_DEPTH {
                    return Err(Error::Limit("directory depth"));
                }
                entry.name = name;
                entry.parent = parent;
                if entry.directory {
                    let mut listing = entry.clone();
                    listing.name = Vec::new();
                    directories.push((listing, Some(image.entries.len()), depth + 1));
                }
                image.entries.push(entry);
            }
        }
        Ok(image)
    }
}

fn both16(bytes: &[u8]) -> Result<u16, Error> {
    let little = u16::from_le_bytes([bytes[0], bytes[1]]);
    if little != u16::from_be_bytes([bytes[2], bytes[3]]) {
        return Err(Error::Malformed("unequal byte orders"));
    }
    Ok(little)
}
fn both32(bytes: &[u8]) -> Result<u32, Error> {
    let little = u32::from_le_bytes(bytes[..4].try_into().unwrap());
    if little != u32::from_be_bytes(bytes[4..8].try_into().unwrap()) {
        return Err(Error::Malformed("unequal byte orders"));
    }
    Ok(little)
}
fn record(raw: &[u8], available: u64) -> Result<Entry, Error> {
    if raw.len() < 34
        || usize::from(raw[0]) != raw.len()
        || raw[32] == 0
        || 33 + usize::from(raw[32]) + usize::from(raw[32].is_multiple_of(2)) > raw.len()
    {
        return Err(Error::Malformed("short directory record or identifier"));
    }
    if raw[1] != 0 || raw[26] != 0 || raw[27] != 0 || raw[25] & 0x80 != 0 {
        return Err(Error::Unsupported(
            "extended attributes, interleaving or multiple extents",
        ));
    }
    if both16(&raw[28..32])? != 1 {
        return Err(Error::Unsupported("file on another volume"));
    }
    let offset = u64::from(both32(&raw[2..10])?) * BLOCK_BYTES;
    let length = u64::from(both32(&raw[10..18])?);
    range(offset, length, available)?;
    Ok(Entry {
        name: Vec::new(),
        parent: None,
        offset,
        length,
        directory: raw[25] & 2 != 0,
    })
}
fn identifier(bytes: &[u8], encoding: NameEncoding) -> Result<Vec<u8>, Error> {
    let mut name = bytes.to_vec();
    if encoding == NameEncoding::Joliet {
        if !bytes.len().is_multiple_of(2) {
            return Err(Error::Malformed("odd Joliet identifier"));
        }
        let words: Vec<_> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|w| u16::from_be_bytes([w[0], w[1]]))
            .collect();
        if words.iter().any(|w| (0xd800..=0xdfff).contains(w)) {
            return Err(Error::Malformed("Joliet identifier is not UCS-2"));
        }
        let text = String::from_utf16(&words).map_err(|_| Error::Malformed("Joliet identifier"))?;
        name = text.into_bytes();
    }
    if let Some(at) = name.iter().rposition(|b| *b == b';')
        && !name[at + 1..].is_empty()
        && name[at + 1..].iter().all(u8::is_ascii_digit)
    {
        name.truncate(at);
    }
    if name.last() == Some(&b'.') {
        name.pop();
    }
    if name.is_empty() || name.contains(&0) || name.contains(&b'/') || name == b"." || name == b".."
    {
        return Err(Error::Malformed("unsafe or empty identifier"));
    }
    Ok(name)
}
