//! ALD volumes with byte-preserving names and link-table resolution.

use std::collections::TryReserveError;
use std::fmt;
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::sync::Arc;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Allocation(TryReserveError),
    Index(&'static str),
    Entry { link: usize, reason: &'static str },
    EntryIndex(usize),
    Volume(u8),
    DuplicateVolume(u8),
    UnreferencedVolume(u8),
    MissingVolume { link: usize, volume: u8 },
    LinkConflict(usize),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => error.fmt(f),
            Self::Allocation(error) => write!(f, "cannot allocate ALD index ({error})"),
            Self::Index(reason) => write!(f, "invalid ALD index ({reason})"),
            Self::Entry { link, reason } => write!(f, "invalid ALD link {link} ({reason})"),
            Self::EntryIndex(index) => write!(f, "no ALD entry at index {index}"),
            Self::Volume(volume) => write!(f, "invalid ALD volume {volume}"),
            Self::DuplicateVolume(volume) => write!(f, "duplicate ALD volume {volume}"),
            Self::UnreferencedVolume(volume) => write!(f, "unreferenced ALD volume {volume}"),
            Self::MissingVolume { link, volume } => {
                write!(f, "ALD link {link} needs missing volume {volume}")
            }
            Self::LinkConflict(link) => write!(f, "conflicting ALD link {link}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Allocation(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<TryReserveError> for Error {
    fn from(error: TryReserveError) -> Self {
        Self::Allocation(error)
    }
}

/// The 16-byte `NL\x01\0` trailer, when present.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Footer {
    pub length: u32,
    pub volume: u8,
    pub entry_count: u32,
}

/// Metadata inconsistencies ignored by the original engine. These never
/// change the caller's volume slot or the range checks on entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Diagnostic {
    FooterLengthMismatch { footer: u32 },
    FooterVolumeMismatch { slot: u8, footer: u8 },
    FooterCountMismatch { entries: usize, footer: u32 },
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FooterLengthMismatch { footer } => write!(
                f,
                "ALD_FOOTER_LENGTH_MISMATCH: expected 16, footer length {footer}"
            ),
            Self::FooterVolumeMismatch { slot, footer } => write!(
                f,
                "ALD_FOOTER_VOLUME_MISMATCH: slot volume {slot}, footer volume {footer}"
            ),
            Self::FooterCountMismatch { entries, footer } => write!(
                f,
                "ALD_FOOTER_COUNT_MISMATCH: {entries} entries, footer count {footer}"
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link {
    /// Zero-based position in the archive's link table.
    pub index: usize,
    pub volume: u8,
    /// One-based index in the volume's sector-pointer table.
    pub entry_index: u16,
}

#[derive(Debug)]
struct Name {
    bytes: Arc<Vec<u8>>,
    start: usize,
}

impl Name {
    fn as_bytes(&self) -> &[u8] {
        &self.bytes[self.start..]
    }
}

/// A borrowed view of one link and its shared header metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry<'a> {
    name: &'a [u8],
    pub link: Link,
    pub header_offset: u64,
    pub header_size: u32,
    pub offset: u64,
    pub size: u32,
    /// Unconverted little-endian timestamp field (Windows FILETIME).
    pub timestamp: u64,
}

impl<'a> Entry<'a> {
    pub fn raw_name(&self) -> &'a [u8] {
        self.name
    }
}

#[derive(Debug)]
struct Header {
    name: Name,
    header_offset: u64,
    header_size: u32,
    size: u32,
    timestamp: u64,
}

struct HeaderPointer {
    offset: u64,
    first_link: u32,
    pointer: u16,
}

#[derive(Debug)]
pub struct Archive<R> {
    source: BufReader<R>,
    volume: u8,
    footer: Option<Footer>,
    // Preserve holes and global positions without expanding each 3-byte link.
    link_bytes: Vec<u8>,
    local_links: Vec<u32>,
    // Zero means unreferenced; other values are one-based header ordinals.
    pointer_headers: Vec<u16>,
    headers: Vec<Header>,
}

impl<R: Read + Seek> Archive<R> {
    /// Inspect one volume. The caller supplies its slot; other volumes' links
    /// remain in `links()` until `ArchiveSet::new` resolves them.
    pub fn open(mut source: R, volume: u8) -> Result<Self, Error> {
        if volume == 0 {
            return Err(Error::Volume(volume));
        }
        let file_size = source.seek(SeekFrom::End(0))?;
        if file_size < 6 {
            return Err(Error::Index("truncated sector-pointer table"));
        }
        source.rewind()?;
        let link_start = sector(read_array(&mut source)?);
        let data_start = sector(read_array(&mut source)?);
        if link_start < 256 || link_start >= data_start || data_start > file_size {
            return Err(Error::Index("tables lie outside the archive"));
        }

        let footer = read_footer(&mut source, file_size)?;
        let data_end = file_size - if footer.is_some() { 16 } else { 0 };
        if data_start > data_end {
            return Err(Error::Index("tables overlap the footer"));
        }
        source.rewind()?;
        let pointers = read_bytes(&mut source, link_start)?;
        let link_bytes = read_bytes(&mut source, data_start - link_start)?;
        let local_count = link_bytes
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|record| record[0] == volume)
            .count();
        // A pointer needs its own and the following 3-byte slot. The format's
        // u16 index also bounds this map, even if the table is much larger.
        let pointer_count = (pointers.len() / 3).saturating_sub(1).min(65536);
        let mut pointer_headers = Vec::new();
        pointer_headers.try_reserve_exact(pointer_count)?;
        pointer_headers.resize(pointer_count, 0u16);
        let mut local_links = Vec::new();
        local_links.try_reserve_exact(local_count)?;
        let mut header_pointers = Vec::new();
        header_pointers.try_reserve_exact(local_count.min(pointer_count.saturating_sub(1)))?;
        for (index, record) in link_bytes.as_chunks::<3>().0.iter().enumerate() {
            if record[0] != volume {
                continue;
            }
            let entry_index = u16::from_le_bytes([record[1], record[2]]);
            let invalid = |reason| Error::Entry {
                link: index,
                reason,
            };
            let seen = pointer_headers
                .get_mut(usize::from(entry_index))
                .filter(|_| entry_index != 0)
                .ok_or_else(|| invalid("sector pointer is outside the table"))?;
            // The 24-bit sector range has fewer than u32::MAX link records.
            local_links.push(index as u32);
            if *seen != 0 {
                continue;
            }
            *seen = 1;
            let pointer = usize::from(entry_index) * 3;
            let bytes = &pointers[pointer..pointer + 3];
            let header_offset = sector([bytes[0], bytes[1], bytes[2]]);
            if header_offset < data_start || header_offset + 16 > data_end {
                return Err(invalid("entry header lies outside the payload"));
            }
            header_pointers.push(HeaderPointer {
                offset: header_offset,
                first_link: index as u32,
                pointer: entry_index,
            });
        }
        header_pointers.sort_unstable_by_key(|pointer| (pointer.offset, pointer.first_link));
        let mut headers: Vec<Header> = Vec::new();
        headers.try_reserve_exact(header_pointers.len())?;
        for pointer in header_pointers {
            let header_offset = pointer.offset;
            let invalid = |reason| Error::Entry {
                link: pointer.first_link as usize,
                reason,
            };
            if headers
                .last()
                .filter(|entry| entry.header_offset == header_offset)
                .is_some()
            {
                pointer_headers[usize::from(pointer.pointer)] = headers.len() as u16;
                continue;
            }
            source.seek(SeekFrom::Start(header_offset))?;
            let header_size = u32::from_le_bytes(read_array(&mut source)?);
            let size = u32::from_le_bytes(read_array(&mut source)?);
            let timestamp = u64::from_le_bytes(read_array(&mut source)?);
            let offset = header_offset + u64::from(header_size);
            if header_size < 17 || offset + u64::from(size) > data_end {
                return Err(invalid("header or data range lies outside the payload"));
            }
            let name_start = header_offset + 16;
            // Ascending offsets make overlapping names suffixes of the last
            // scanned name. Share those bytes instead of reading or copying
            // them again, even when the headers have different offsets.
            let previous = headers.last().filter(|entry| {
                name_start <= entry.header_offset + 16 + entry.name.as_bytes().len() as u64
            });
            let name = if let Some(previous) = previous {
                let previous_start = previous.header_offset + 16;
                let terminator = previous_start + previous.name.as_bytes().len() as u64;
                if name_start == terminator || terminator >= offset {
                    return Err(invalid("empty or unterminated name"));
                }
                Name {
                    bytes: Arc::clone(&previous.name.bytes),
                    start: previous.name.start + (name_start - previous_start) as usize,
                }
            } else {
                Name {
                    bytes: Arc::new(read_name(
                        &mut source,
                        u64::from(header_size) - 16,
                        pointer.first_link as usize,
                    )?),
                    start: 0,
                }
            };
            headers.push(Header {
                name,
                header_offset,
                header_size,
                size,
                timestamp,
            });
            // There are at most 65535 nonzero u16 pointer indices.
            pointer_headers[usize::from(pointer.pointer)] = headers.len() as u16;
        }
        Ok(Self {
            source: BufReader::with_capacity(file_size.min(8192) as usize, source),
            volume,
            footer,
            link_bytes,
            local_links,
            pointer_headers,
            headers,
        })
    }

    pub fn volume(&self) -> u8 {
        self.volume
    }
    pub fn footer(&self) -> Option<Footer> {
        self.footer
    }
    pub fn links(&self) -> impl DoubleEndedIterator<Item = Link> + '_ {
        self.link_bytes
            .as_chunks::<3>()
            .0
            .iter()
            .enumerate()
            .filter(|(_, record)| record[0] != 0)
            .map(|(index, record)| link(index, *record))
    }

    /// Local entries in global link order. Use `entry` for constant-time lookup.
    pub fn entries(&self) -> impl ExactSizeIterator<Item = Entry<'_>> + DoubleEndedIterator {
        self.local_links
            .iter()
            .map(|&index| self.entry_for_link(self.link_at(index as usize)))
    }

    /// Look up a local dense ordinal, excluding holes and other volumes.
    pub fn entry(&self, index: usize) -> Option<Entry<'_>> {
        self.local_links
            .get(index)
            .map(|&index| self.entry_for_link(self.link_at(index as usize)))
    }

    fn link_at(&self, index: usize) -> Link {
        link(index, self.link_bytes.as_chunks::<3>().0[index])
    }

    fn entry_for_link(&self, link: Link) -> Entry<'_> {
        let header =
            &self.headers[usize::from(self.pointer_headers[usize::from(link.entry_index)]) - 1];
        Entry {
            name: header.name.as_bytes(),
            link,
            header_offset: header.header_offset,
            header_size: header.header_size,
            offset: header.header_offset + u64::from(header.header_size),
            size: header.size,
            timestamp: header.timestamp,
        }
    }

    pub fn diagnostics(&self) -> impl Iterator<Item = Diagnostic> {
        let length = self
            .footer
            .filter(|footer| footer.length != 16)
            .map(|footer| Diagnostic::FooterLengthMismatch {
                footer: footer.length,
            });
        let volume = self
            .footer
            .filter(|footer| footer.volume != self.volume)
            .map(|footer| Diagnostic::FooterVolumeMismatch {
                slot: self.volume,
                footer: footer.volume,
            });
        let count = self
            .footer
            .filter(|footer| u64::from(footer.entry_count) != self.local_links.len() as u64)
            .map(|footer| Diagnostic::FooterCountMismatch {
                entries: self.local_links.len(),
                footer: footer.entry_count,
            });
        [length, volume, count].into_iter().flatten()
    }

    /// Stream a local entry. An I/O error may leave a prefix in `output`.
    pub fn write_entry(&mut self, index: usize, output: &mut impl Write) -> Result<(), Error> {
        let &global = self
            .local_links
            .get(index)
            .ok_or(Error::EntryIndex(index))?;
        self.write_link(self.link_at(global as usize), output)
    }

    fn write_link(&mut self, link: Link, output: &mut impl Write) -> Result<(), Error> {
        let entry = self.entry_for_link(link);
        let (offset, size) = (entry.offset, u64::from(entry.size));
        self.source.seek(SeekFrom::Start(offset))?;
        if io::copy(&mut (&mut self.source).take(size), output)? != size {
            return Err(Error::Entry {
                link: link.index,
                reason: "truncated entry data",
            });
        }
        Ok(())
    }
}

/// A complete set of volumes, in global link order.
#[derive(Debug)]
pub struct ArchiveSet<R> {
    archives: Vec<Archive<R>>,
    slots: [Option<usize>; 256],
    locations: Vec<u32>,
}

impl<R: Read + Seek> ArchiveSet<R> {
    pub fn new(archives: Vec<Archive<R>>) -> Result<Self, Error> {
        let mut slots = [None; 256];
        for (index, archive) in archives.iter().enumerate() {
            if slots[usize::from(archive.volume)].replace(index).is_some() {
                return Err(Error::DuplicateVolume(archive.volume));
            }
        }
        if let Some(first) = archives.first() {
            for archive in &archives[1..] {
                let mut left = first.links();
                let mut right = archive.links();
                let conflict = loop {
                    match (left.next(), right.next()) {
                        (Some(a), Some(b)) if a == b => {}
                        (Some(a), Some(b)) => break Some(a.index.min(b.index)),
                        (Some(link), None) | (None, Some(link)) => break Some(link.index),
                        (None, None) => break None,
                    }
                };
                if let Some(index) = conflict {
                    return Err(Error::LinkConflict(index));
                }
            }
            for link in first.links() {
                if slots[usize::from(link.volume)].is_none() {
                    return Err(Error::MissingVolume {
                        link: link.index,
                        volume: link.volume,
                    });
                }
            }
        }
        for archive in &archives {
            if archive.local_links.is_empty() {
                return Err(Error::UnreferencedVolume(archive.volume));
            }
        }
        let mut locations = Vec::new();
        locations.try_reserve_exact(
            archives
                .iter()
                .map(|archive| archive.local_links.len())
                .sum(),
        )?;
        if let Some(first) = archives.first() {
            locations.extend(first.links().map(|link| link.index as u32));
        }
        Ok(Self {
            archives,
            slots,
            locations,
        })
    }

    pub fn volumes(&self) -> &[Archive<R>] {
        &self.archives
    }

    /// Entries in global link order. Use `entry` for constant-time lookup.
    pub fn entries(&self) -> impl ExactSizeIterator<Item = Entry<'_>> + DoubleEndedIterator {
        self.locations
            .iter()
            .map(|&index| self.entry_at_link(index as usize))
    }

    /// Look up a dense global ordinal, excluding holes.
    pub fn entry(&self, index: usize) -> Option<Entry<'_>> {
        self.locations
            .get(index)
            .map(|&index| self.entry_at_link(index as usize))
    }

    fn entry_at_link(&self, index: usize) -> Entry<'_> {
        let link = self.archives[0].link_at(index);
        self.archives[self.slots[usize::from(link.volume)].unwrap()].entry_for_link(link)
    }

    pub fn write_entry(&mut self, index: usize, output: &mut impl Write) -> Result<(), Error> {
        let &global = self.locations.get(index).ok_or(Error::EntryIndex(index))?;
        let link = self.archives[0].link_at(global as usize);
        self.archives[self.slots[usize::from(link.volume)].unwrap()].write_link(link, output)
    }
}

fn link(index: usize, record: [u8; 3]) -> Link {
    Link {
        index,
        volume: record[0],
        entry_index: u16::from_le_bytes([record[1], record[2]]),
    }
}

fn sector(bytes: [u8; 3]) -> u64 {
    u64::from(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], 0])) * 256
}

fn read_array<const N: usize>(source: &mut impl Read) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    source.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn read_bytes(source: &mut impl Read, length: u64) -> Result<Vec<u8>, Error> {
    let length = usize::try_from(length).map_err(|_| Error::Index("table is too large"))?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(length)?;
    bytes.resize(length, 0);
    source.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn read_name(source: &mut impl Read, length: u64, link: usize) -> Result<Vec<u8>, Error> {
    let length = usize::try_from(length).map_err(|_| Error::Entry {
        link,
        reason: "name is too large",
    })?;
    let mut name = Vec::new();
    let mut chunk = [0; 256];
    let mut consumed = 0;
    while consumed < length {
        let count = (length - consumed).min(chunk.len());
        source.read_exact(&mut chunk[..count])?;
        let end = chunk[..count]
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(count);
        let required = name.len() + end;
        if required > name.capacity() {
            let capacity = name.capacity().saturating_mul(2).max(required).min(length);
            name.try_reserve_exact(capacity - name.len())?;
        }
        name.extend_from_slice(&chunk[..end]);
        if end != count {
            if !name.is_empty() {
                return Ok(name);
            }
            break;
        }
        consumed += count;
    }
    Err(Error::Entry {
        link,
        reason: "empty or unterminated name",
    })
}

fn read_footer(source: &mut (impl Read + Seek), size: u64) -> Result<Option<Footer>, Error> {
    if size < 16 {
        return Ok(None);
    }
    source.seek(SeekFrom::Start(size - 16))?;
    let bytes: [u8; 16] = read_array(source)?;
    if &bytes[..4] != b"NL\x01\0" {
        return Ok(None);
    }
    Ok(Some(Footer {
        length: u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
        volume: bytes[8],
        entry_count: u32::from_le_bytes([bytes[9], bytes[10], bytes[11], 0]),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::mem::size_of;

    #[test]
    fn ten_million_links_fit_a_fixed_112_mib_index_budget() {
        const LINKS: usize = 10_000_000;
        const BUDGET: usize = 112 * 1024 * 1024;
        let data_start = 256 + (LINKS * 3).next_multiple_of(256);
        let mut bytes = vec![0; data_start + 32];
        bytes[0] = 1;
        bytes[3..6].copy_from_slice(&(data_start as u32 / 256).to_le_bytes()[..3]);
        for record in bytes[256..256 + LINKS * 3].as_chunks_mut::<3>().0 {
            record.copy_from_slice(&[1, 1, 0]);
        }
        bytes[data_start] = 32;
        bytes[data_start + 16] = b'a';
        let archive = Archive::open(Cursor::new(bytes), 1).unwrap();
        assert_eq!(archive.entries().len(), LINKS);
        assert_eq!(archive.headers.len(), 1);
        let mut set = ArchiveSet::new(vec![archive]).unwrap();
        let archive = &set.archives[0];
        // Count retained index capacities, excluding the caller's source data.
        let retained = size_of::<ArchiveSet<Cursor<Vec<u8>>>>()
            + set.archives.capacity() * size_of::<Archive<Cursor<Vec<u8>>>>()
            + set.locations.capacity() * size_of::<u32>()
            + archive.link_bytes.capacity()
            + archive.local_links.capacity() * size_of::<u32>()
            + archive.pointer_headers.capacity() * size_of::<u16>()
            + archive.headers.capacity() * size_of::<Header>()
            + archive.headers[0].name.bytes.capacity()
            + archive.source.capacity();
        assert!(
            retained <= BUDGET,
            "index uses {retained} bytes, budget {BUDGET}"
        );
        eprintln!("10M retained index: {retained} bytes (budget {BUDGET})");
        // Repeated high ordinals exercise direct lookup and writing; scanning
        // from zero for each access would be quadratic.
        for index in (0..20_000).map(|index| LINKS - 1 - index * 499) {
            assert_eq!(set.entry(index).unwrap().link.index, index);
            set.write_entry(index, &mut io::sink()).unwrap();
        }
    }
}
