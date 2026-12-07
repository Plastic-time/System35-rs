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
        assert_eq!(
            entry.components,
            [b"GAMEDATA".to_vec(), b"TESTSA.ALD".to_vec()]
        );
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
    assert_eq!(parsed.entries[1].components[1], b"ExampleSA.ALD");
    let parsed = open(fixture::image(&[(b"NAME.;12", b"x")], false), false).unwrap();
    assert_eq!(parsed.entries[1].components[1], b"NAME");
}
#[test]
fn primary_names_keep_shift_jis_bytes_including_a_backslash_trail_byte() {
    let image = fixture::image(&[(b"\x83\x5cSA.ALD;1", b"x")], false);
    assert_eq!(
        open(image, false).unwrap().entries[1].components[1],
        b"\x83\x5cSA.ALD"
    );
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
        open(image, false),
        Err(Error::Limit("directory depth"))
    ));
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
