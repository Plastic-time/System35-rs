use std::cell::Cell;
use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::ops::Range;
use std::rc::Rc;
use system35_core::ald::Archive;

mod support;
use support::set_pointer;

#[derive(Default)]
struct Reads {
    bytes: Cell<usize>,
    calls: Cell<usize>,
}

struct Metered {
    source: Cursor<Vec<u8>>,
    reads: Rc<Reads>,
    budget: usize,
    forbidden: Option<Range<u64>>,
    payload_start: u64,
}

impl Read for Metered {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        let start = self.source.position();
        let available = (self.source.get_ref().len() as u64).saturating_sub(start);
        let count = output.len().min(available as usize);
        self.reads.calls.set(self.reads.calls.get() + 1);
        if start >= self.payload_start && output.len() > 256 {
            return Err(io::Error::other("ALD payload read exceeds one name chunk"));
        }
        if self.reads.bytes.get() + count > self.budget {
            return Err(io::Error::other("ALD read budget exceeded"));
        }
        if self
            .forbidden
            .as_ref()
            .is_some_and(|range| start < range.end && start + count as u64 > range.start)
        {
            return Err(io::Error::other("read beyond allowed name chunk"));
        }
        let count = self.source.read(output)?;
        self.reads.bytes.set(self.reads.bytes.get() + count);
        Ok(count)
    }
}

impl Seek for Metered {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.source.seek(position)
    }
}

fn metered(bytes: Vec<u8>, budget: usize, forbidden: Option<Range<u64>>) -> (Metered, Rc<Reads>) {
    let reads = Rc::new(Reads::default());
    let payload_start = u64::from(u32::from_le_bytes([bytes[3], bytes[4], bytes[5], 0])) * 256;
    (
        Metered {
            source: Cursor::new(bytes),
            reads: Rc::clone(&reads),
            budget,
            forbidden,
            payload_start,
        },
        reads,
    )
}

fn footer(bytes: &mut Vec<u8>, count: usize) {
    bytes.extend(b"NL\x01\0");
    bytes.extend(16u32.to_le_bytes());
    bytes.push(1);
    bytes.extend(&count.to_le_bytes()[..3]);
    bytes.extend([0; 4]);
}

fn repeated_header(links: usize, header_size: usize, name: &[u8]) -> (Vec<u8>, usize) {
    let data_start = 256 + (links * 3).next_multiple_of(256);
    let mut bytes = vec![0; data_start + header_size];
    set_pointer(&mut bytes, 0, 256);
    set_pointer(&mut bytes, 1, data_start);
    for link in bytes[256..256 + links * 3].as_chunks_mut::<3>().0 {
        link.copy_from_slice(&[1, 1, 0]);
    }
    bytes[data_start..data_start + 4].copy_from_slice(&(header_size as u32).to_le_bytes());
    bytes[data_start + 16..data_start + 16 + name.len()].copy_from_slice(name);
    footer(&mut bytes, links);
    (bytes, data_start)
}

#[test]
fn many_links_to_large_padded_header_read_and_store_one_name() {
    let name = b"\x87\x90.SCO";
    let (bytes, data_start) = repeated_header(1000, 1024 * 1024, name);
    let read_budget = data_start + 6 + 16 + 16 + 256;
    let (source, reads) = metered(bytes, read_budget, None);
    let archive = Archive::open(source, 1).unwrap();
    assert_eq!(archive.entries().len(), 1000);
    assert!(reads.bytes.get() <= read_budget);
    assert!(reads.calls.get() <= 9, "{} read calls", reads.calls.get());
    for entry in archive.entries() {
        assert_eq!(entry.raw_name(), name);
        assert!(std::ptr::eq(
            entry.raw_name().as_ptr(),
            archive.entry(0).unwrap().raw_name().as_ptr()
        ));
    }
}

#[test]
fn distinct_pointer_indices_to_one_header_share_metadata_and_name_reads() {
    let (mut bytes, data_start) = repeated_header(1000, 1024 * 1024, b"shared");
    set_pointer(&mut bytes, 2, data_start);
    for (index, record) in bytes[256..256 + 3000]
        .as_chunks_mut::<3>()
        .0
        .iter_mut()
        .enumerate()
    {
        record[1] = (index % 2 + 1) as u8;
    }
    let budget = data_start + 6 + 16 + 16 + 256;
    let (source, reads) = metered(bytes, budget, None);
    let archive = Archive::open(source, 1).unwrap();
    let first = archive.entry(0).unwrap();
    for (index, entry) in archive.entries().enumerate() {
        assert_eq!(entry.link.entry_index, (index % 2 + 1) as u16);
        assert_eq!(entry.raw_name(), b"shared");
        assert!(std::ptr::eq(
            entry.raw_name().as_ptr(),
            first.raw_name().as_ptr()
        ));
    }
    assert!(reads.bytes.get() <= budget);
    assert!(reads.calls.get() <= 9, "{} read calls", reads.calls.get());
}

#[test]
fn long_shared_names_are_read_and_stored_once() {
    let mut calls = Vec::new();
    for header_size in [1024 * 1024, 16 * 1024 * 1024] {
        let name = vec![b'n'; header_size - 17];
        let (bytes, data_start) = repeated_header(1000, header_size, &name);
        let expected_reads = data_start + 6 + 16 + 16 + name.len() + 1;
        let (source, reads) = metered(bytes, expected_reads, None);
        let archive = Archive::open(source, 1).unwrap();
        assert_eq!(reads.bytes.get(), expected_reads);
        assert_eq!(archive.entry(0).unwrap().raw_name(), name);
        calls.push((
            header_size,
            reads.calls.get(),
            8 + (header_size - 16).div_ceil(256),
        ));
        for entry in archive.entries() {
            assert!(std::ptr::eq(
                entry.raw_name().as_ptr(),
                archive.entry(0).unwrap().raw_name().as_ptr()
            ));
        }
    }
    eprintln!("long-name reads (header bytes, calls, budget): {calls:?}");
    assert!(
        calls.iter().all(|&(_, actual, budget)| actual <= budget),
        "{calls:?}"
    );
}

#[test]
fn short_names_read_at_most_one_chunk_within_the_header() {
    for header_size in [32, 1024 * 1024] {
        let (mut bytes, data_start) = repeated_header(1, header_size, b"a");
        let trailer = bytes.split_off(data_start + header_size);
        bytes.extend([b'p'; 256]);
        bytes.extend(trailer);
        bytes[data_start + 4..data_start + 8].copy_from_slice(&256u32.to_le_bytes());
        let chunk_size = (header_size - 16).min(256);
        let forbidden =
            (data_start + 16 + chunk_size) as u64..(data_start + header_size + 256) as u64;
        let budget = data_start + 6 + 16 + 16 + chunk_size;
        let (source, reads) = metered(bytes, budget, Some(forbidden));
        let archive = Archive::open(source, 1).unwrap();
        assert_eq!(archive.entry(0).unwrap().raw_name(), b"a");
        assert!(reads.bytes.get() <= budget);
        assert!(reads.calls.get() <= 9, "{} read calls", reads.calls.get());
    }
}

#[test]
fn distinct_overlapping_headers_share_name_suffixes_without_a_work_limit() {
    let count = 1000;
    let table_size = ((count + 2) * 3usize).next_multiple_of(256);
    let data_start = table_size + (count * 3).next_multiple_of(256);
    let last_header = data_start + (count - 1) * 256;
    // All metadata bytes are nonzero, so the first name extends through every
    // later header. Each later name is a suffix of the same byte sequence.
    let header_size = 0x0101_0101;
    let terminator = last_header + 16 + 64;
    let mut bytes = vec![0; last_header + header_size * 2];
    bytes[data_start + 16..terminator].fill(b'n');
    set_pointer(&mut bytes, 0, table_size);
    for index in 0..count {
        let at = data_start + index * 256;
        set_pointer(&mut bytes, index + 1, at);
        bytes[at..at + 16].fill(1);
        let link = table_size + index * 3;
        bytes[link] = 1;
        // Reverse link order also checks that parsing by offset preserves the
        // archive's public link order.
        bytes[link + 1..link + 3].copy_from_slice(&((count - index) as u16).to_le_bytes());
    }
    footer(&mut bytes, count);
    let name_reads = (terminator - (data_start + 16) + 1).next_multiple_of(256);
    let read_budget = data_start + 6 + 16 + count * 16 + name_reads;
    let (source, reads) = metered(bytes, read_budget, None);
    let archive = Archive::open(source, 1).unwrap();
    assert!(reads.bytes.get() <= read_budget);
    assert!(
        reads.calls.get() <= 5 + count * 3 + name_reads / 256,
        "{} read calls",
        reads.calls.get()
    );
    assert_eq!(archive.entries().len(), count);
    let first_name = archive.entries().last().unwrap().raw_name();
    for (index, entry) in archive.entries().enumerate() {
        let displacement = (count - index - 1) * 256;
        assert_eq!(entry.link.index, index);
        assert_eq!(entry.raw_name(), &first_name[displacement..]);
        assert!(std::ptr::eq(
            entry.raw_name().as_ptr(),
            first_name.as_ptr().wrapping_add(displacement)
        ));
    }
}
