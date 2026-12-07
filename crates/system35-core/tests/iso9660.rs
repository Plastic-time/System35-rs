use std::io::{Cursor, Read, Seek, SeekFrom};
use system35_core::audio::cue::CueSheet;
use system35_core::iso9660::{Error, FileReader, Image, Layout, NameEncoding, SectorReader};

#[path = "support/iso.rs"]
mod fixture;

fn layout(raw: bool, length: usize) -> Layout {
    let sheet = CueSheet::parse(&format!(
        "FILE disc.img BINARY\nTRACK 1 MODE1/{}\nINDEX 1 00:00:00\n",
        if raw { 2352 } else { 2048 }
    ))
    .unwrap();
    Layout::from_cue(&sheet, 1, length as u64).unwrap()
}
fn open(bytes: Vec<u8>, raw: bool) -> Result<Image, Error> {
    let sheet = CueSheet::parse(&format!(
        "FILE disc.img BINARY\nTRACK 1 MODE1/{}\nINDEX 1 00:00:00\n",
        if raw { 2352 } else { 2048 }
    ))
    .unwrap();
    let layout = Layout::from_cue(&sheet, 1, bytes.len() as u64)?;
    Image::read(&mut SectorReader::new(Cursor::new(bytes), layout)?)
}
#[test]
fn raw_and_cooked_files_read_across_sectors_without_headers_or_neighbours() {
    let payload: Vec<_> = (0..5001).map(|n| (n % 251) as u8).collect();
    let image = fixture::image(&[(b"TESTSA.ALD;1", &payload)], false);
    for raw in [false, true] {
        let bytes = if raw {
            fixture::raw(&image, 0, 0)
        } else {
            image.clone()
        };
        let layout = layout(raw, bytes.len());
        let parsed = open(bytes.clone(), raw).unwrap();
        assert_eq!(parsed.encoding, NameEncoding::Primary);
        assert_eq!(parsed.entries.len(), 2);
        let entry = &parsed.entries[1];
        assert_eq!(parsed.path(1), [&b"GAMEDATA"[..], b"TESTSA.ALD"]);
        assert_eq!(entry.parent, Some(0));
        let sectors = SectorReader::new(Cursor::new(bytes), layout).unwrap();
        let mut file = FileReader::new(sectors, entry.offset, entry.length).unwrap();
        let mut actual = Vec::new();
        file.read_to_end(&mut actual).unwrap();
        assert_eq!(actual, payload);
        assert_eq!(file.read(&mut [0; 1]).unwrap(), 0);
        file.seek(SeekFrom::End(-3)).unwrap();
        let mut tail = [0; 3];
        file.read_exact(&mut tail).unwrap();
        assert_eq!(tail, payload[4998..]);
        assert!(file.seek(SeekFrom::End(1)).is_err());
        assert!(file.seek(SeekFrom::Start(u64::MAX)).is_err());
        assert!(file.seek(SeekFrom::Current(-5002)).is_err());
        file.seek(SeekFrom::Current(-3)).unwrap();
        assert_eq!(file.stream_position().unwrap(), 4998);
    }
}
#[test]
fn joliet_wins_over_primary_and_versions_and_empty_extensions_are_removed() {
    let name = fixture::name("ExampleSA.ALD;1", true);
    let mut image = fixture::image(&[(&name, &[1, 2, 3])], true);
    // A different primary root must not supply the selected names.
    fixture::directory(
        &mut image,
        22,
        &[fixture::record(b"PRIMARY.;1", 24, 3, false)],
    );
    fixture::number32(&mut image[16 * 2048 + 158..16 * 2048 + 166], 22);
    let parsed = open(image, false).unwrap();
    assert_eq!(parsed.encoding, NameEncoding::Joliet);
    assert_eq!(parsed.entries[1].name, b"ExampleSA.ALD");
    let parsed = open(fixture::image(&[(b"NAME.;12", b"x")], false), false).unwrap();
    assert_eq!(parsed.entries[1].name, b"NAME");
}
#[test]
fn primary_names_keep_shift_jis_bytes_including_a_backslash_trail_byte() {
    let image = fixture::image(&[(b"\x83\x5cSA.ALD;1", b"x")], false);
    assert_eq!(
        open(image, false).unwrap().entries[1].name,
        b"\x83\x5cSA.ALD"
    );
}

#[test]
fn file_views_validate_their_own_extent_even_with_a_reader_that_allows_past_eof_seeks() {
    for (offset, length) in [(15, 2), (16, 1), (u64::MAX, 1)] {
        assert!(matches!(
            FileReader::new(Cursor::new([0; 16]), offset, length),
            Err(Error::Bounds { .. })
        ));
    }
    let mut last = FileReader::new(Cursor::new([7; 16]), 15, 1).unwrap();
    let mut byte = [0];
    last.read_exact(&mut byte).unwrap();
    assert_eq!(byte, [7]);
    assert_eq!(last.read(&mut byte).unwrap(), 0);
    let mut empty = FileReader::new(Cursor::new([0; 16]), 16, 0).unwrap();
    assert_eq!(empty.read(&mut byte).unwrap(), 0);
}
#[test]
fn the_data_track_can_start_later_and_cannot_borrow_audio_sectors() {
    let image = fixture::image(&[(b"EXAMPLESA.ALD;1", b"x")], false);
    let blocks = image.len() / 2048;
    let raw = fixture::raw(&image, 3, 2);
    let end = blocks + 3;
    let sheet = CueSheet::parse(&format!("FILE disc.img BINARY\nTRACK 1 MODE1/2352\nINDEX 1 00:00:03\nTRACK 2 AUDIO\nINDEX 1 00:00:{end:02}\n")).unwrap();
    let layout = Layout::from_cue(&sheet, 1, raw.len() as u64).unwrap();
    assert_eq!(layout.byte_len(), image.len() as u64);
    let mut reader = SectorReader::new(Cursor::new(raw), layout).unwrap();
    assert_eq!(Image::read(&mut reader).unwrap().entries.len(), 2);
    assert!(reader.seek(SeekFrom::End(1)).is_err());
    reader.seek(SeekFrom::End(0)).unwrap();
    assert_eq!(reader.read(&mut [0; 1]).unwrap(), 0);
    assert!(Layout::from_cue(&sheet, 2, (end + 2) as u64 * 2352).is_err());
    assert!(Layout::from_cue(&sheet, 1, 1).is_err());
    assert!(Layout::from_cue(&sheet, 1, 2352 * 5).is_err());
}
#[test]
fn malformed_records_and_extents_return_typed_errors() {
    let image = fixture::image(&[(b"EXAMPLESA.ALD;1", b"x")], false);
    let record = 21 * 2048 + 68;
    for (at, value) in [
        (record, 33),
        (record + 32, 250),
        (record + 26, 1),
        (record + 25, 128),
        (16 * 2048 + 1, 0),
    ] {
        let mut bad = image.clone();
        bad[at] = value;
        assert!(open(bad, false).is_err(), "offset {at}");
    }
    for (at, n) in [
        (record + 2, 9999),
        (record + 10, u32::MAX),
        (16 * 2048 + 80, 9999),
    ] {
        let mut bad = image.clone();
        fixture::number32(&mut bad[at..at + 8], n);
        assert!(
            matches!(open(bad, false), Err(Error::Bounds { .. })),
            "offset {at}"
        );
    }
    let mut bad = image.clone();
    bad[record + 6] ^= 1;
    assert!(matches!(
        open(bad, false),
        Err(Error::Malformed("unequal byte orders"))
    ));
    for blocks in 0..image.len() / 2048 {
        let bad = image[..blocks * 2048].to_vec();
        assert!(open(bad, false).is_err(), "blocks {blocks}");
    }
    let mut sectors =
        SectorReader::new(Cursor::new(image.clone()), layout(false, image.len())).unwrap();
    assert!(FileReader::new(&mut sectors, u64::MAX, 1).is_err());
    assert!(SectorReader::new(Cursor::new(vec![0; 1]), layout(false, image.len())).is_err());
}
#[test]
fn one_raw_read_across_a_sector_boundary_skips_the_next_header() {
    // A single large read must stop at each 2048-byte block, so the next
    // raw sector's sync and header bytes never reach the caller.
    let cooked: Vec<_> = (0..3 * 2048).map(|n| (n % 253) as u8).collect();
    let raw = fixture::raw(&cooked, 0, 0);
    let mut sectors = SectorReader::new(Cursor::new(raw), layout(true, 3 * 2352)).unwrap();
    sectors.seek(SeekFrom::Start(2040)).unwrap();
    let mut out = [0; 2100];
    sectors.read_exact(&mut out).unwrap();
    assert_eq!(out[..], cooked[2040..4140]);
}
#[test]
fn partly_overlapping_directory_extents_are_rejected() {
    // GAMEDATA covers blocks 21 and 22; a sibling directory starts inside it.
    // Overlaps would let directory reads exceed the volume.
    let mut image = fixture::image(&[], false);
    fixture::directory(
        &mut image,
        20,
        &[
            fixture::record(&[0], 20, 2048, true),
            fixture::record(&[1], 20, 2048, true),
            fixture::record(b"GAMEDATA", 21, 4096, true),
            fixture::record(b"INSIDE", 22, 2048, true),
        ],
    );
    assert!(matches!(
        open(image, false),
        Err(Error::Malformed("directory cycle or shared extent"))
    ));
}
#[test]
fn directory_cycles_sizes_and_depth_are_bounded() {
    let mut image = fixture::image(&[(b"EXAMPLESA.ALD;1", b"x")], false);
    fixture::directory(&mut image, 21, &[fixture::record(b"LOOP", 20, 2048, true)]);
    assert!(matches!(
        open(image, false),
        Err(Error::Malformed("directory cycle or shared extent"))
    ));
    let mut image = fixture::image(&[], false);
    fixture::number32(&mut image[16 * 2048 + 166..16 * 2048 + 174], 33);
    assert!(matches!(
        open(image, false),
        Err(Error::Malformed("directory size"))
    ));
    let mut image = vec![0; 80 * 2048];
    fixture::descriptor(&mut image[16 * 2048..17 * 2048], 1, 80, 20);
    image[17 * 2048] = 255;
    image[17 * 2048 + 1..17 * 2048 + 7].copy_from_slice(b"CD001\x01");
    for block in 20..53 {
        fixture::directory(
            &mut image,
            block,
            &[fixture::record(b"N", block as u32 + 1, 2048, true)],
        );
    }
    assert!(matches!(
        open(image.clone(), false),
        Err(Error::Limit("directory depth"))
    ));
    image[52 * 2048..53 * 2048].fill(0);
    assert_eq!(open(image, false).unwrap().entries.len(), 32);
}

#[test]
fn directory_allocation_and_entry_limits_accept_the_boundary_and_refuse_the_next() {
    use system35_core::iso9660::{MAX_DIRECTORY_BYTES, MAX_ENTRIES};
    // A virtual zero tail keeps the fixture small while exposing a real
    // logical volume large enough for the declared directory extent.
    struct Sparse {
        prefix: Vec<u8>,
        at: u64,
        length: u64,
    }
    impl Read for Sparse {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            let count = (out.len() as u64).min(self.length - self.at) as usize;
            out[..count].fill(0);
            if self.at < self.prefix.len() as u64 {
                let n = count.min(self.prefix.len() - self.at as usize);
                out[..n].copy_from_slice(&self.prefix[self.at as usize..self.at as usize + n]);
            }
            self.at += count as u64;
            Ok(count)
        }
    }
    impl Seek for Sparse {
        fn seek(&mut self, from: SeekFrom) -> std::io::Result<u64> {
            self.at = match from {
                SeekFrom::Start(n) => n,
                SeekFrom::End(0) => self.length,
                _ => unreachable!(),
            };
            Ok(self.at)
        }
    }
    for length in [MAX_DIRECTORY_BYTES, MAX_DIRECTORY_BYTES + 2048] {
        let total = 20 * 2048 + length;
        let mut prefix = fixture::image(&[], false);
        fixture::number32(
            &mut prefix[16 * 2048 + 80..16 * 2048 + 88],
            (total / 2048) as u32,
        );
        fixture::number32(&mut prefix[16 * 2048 + 166..16 * 2048 + 174], length as u32);
        // An empty root, with no directory aliases inside the sparse tail.
        prefix[20 * 2048..].fill(0);
        let result = Image::read(&mut Sparse {
            prefix,
            at: 0,
            length: total,
        });
        if length == MAX_DIRECTORY_BYTES {
            assert!(result.is_ok());
        } else {
            assert!(matches!(result, Err(Error::Limit("directory bytes"))));
        }
    }
    let file = fixture::record(b"FILE;1", 0, 0, false);
    let per_block = 2048 / file.len();
    for count in [MAX_ENTRIES, MAX_ENTRIES + 1] {
        let directory_blocks = count.div_ceil(per_block);
        let blocks = 20 + directory_blocks;
        let mut bytes = vec![0; blocks * 2048];
        fixture::descriptor(&mut bytes[16 * 2048..17 * 2048], 1, blocks as u32, 20);
        fixture::number32(
            &mut bytes[16 * 2048 + 166..16 * 2048 + 174],
            (directory_blocks * 2048) as u32,
        );
        bytes[17 * 2048] = 255;
        bytes[17 * 2048 + 1..17 * 2048 + 7].copy_from_slice(b"CD001\x01");
        for index in 0..count {
            let at = (20 + index / per_block) * 2048 + index % per_block * file.len();
            bytes[at..at + file.len()].copy_from_slice(&file);
        }
        let result = open(bytes, false);
        if count == MAX_ENTRIES {
            assert_eq!(result.unwrap().entries.len(), count);
        } else {
            assert!(matches!(result, Err(Error::Limit("directory entries"))));
        }
    }
}
#[test]
fn descriptor_terminators_byte_orders_block_sizes_and_joliet_names_are_checked() {
    let name = fixture::name("FILE;1", true);
    let image = fixture::image(&[(&name, b"x")], true);
    for (at, value) in [
        (17 * 2048 + 130, 1),
        (17 * 2048 + 128, 1),
        (21 * 2048 + 68 + 32, 3),
    ] {
        let mut bad = image.clone();
        bad[at] = value;
        assert!(open(bad, false).is_err());
    }
    let mut bad = image.clone();
    bad[21 * 2048 + 68 + 33..21 * 2048 + 68 + 35].copy_from_slice(&[0xd8, 0]);
    assert!(matches!(
        open(bad, false),
        Err(Error::Malformed("Joliet identifier is not UCS-2"))
    ));
    let mut bad = image;
    bad[18 * 2048] = 0;
    assert!(open(bad, false).is_err());
}
