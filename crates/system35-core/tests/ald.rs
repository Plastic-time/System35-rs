use std::io::{self, Cursor, Seek, SeekFrom};
use system35_core::ald::{Archive, ArchiveSet, Diagnostic, Error, Footer};

mod support;
use support::{fixture, set_pointer};

fn open(bytes: Vec<u8>, volume: u8) -> Result<Archive<Cursor<Vec<u8>>>, Error> {
    Archive::open(Cursor::new(bytes), volume)
}

#[test]
fn reads_headers_raw_names_timestamps_and_optional_footer() {
    for footer in [true, false] {
        let mut archive = open(
            fixture(1, &[(b"\xbd\xc0\xb0\xc4.SCO", b"S350")], &[(1, 1)], footer),
            1,
        )
        .unwrap();
        assert_eq!(
            archive.footer(),
            footer.then_some(Footer {
                length: 16,
                volume: 1,
                entry_count: 1
            })
        );
        assert_eq!(archive.diagnostics().count(), 0);
        let entry = archive.entry(0).unwrap();
        assert_eq!(entry.raw_name(), b"\xbd\xc0\xb0\xc4.SCO");
        assert_eq!(
            (
                entry.header_offset,
                entry.offset,
                entry.header_size,
                entry.size,
                entry.timestamp
            ),
            (512, 544, 32, 4, 123456789)
        );
        let mut output = Vec::new();
        archive.write_entry(0, &mut output).unwrap();
        assert_eq!(output, b"S350");
        assert!(matches!(
            archive.write_entry(1, &mut output),
            Err(Error::EntryIndex(1))
        ));
    }
}

#[test]
fn resolves_two_volumes_in_link_order_with_holes_and_high_index_bytes() {
    let records: Vec<_> = (0..257)
        .map(|_| (b"x".as_slice(), b"data".as_slice()))
        .collect();
    let mut links = vec![(0, 0); 259];
    links[0] = (2, 1);
    for i in 0..257 {
        links[i + 2] = (1, (i + 1) as u16);
    }
    let a = open(fixture(1, &records, &links, true), 1).unwrap();
    let b = open(fixture(2, &[(b"b", b"second")], &links, true), 2).unwrap();
    let mut set = ArchiveSet::new(vec![b, a]).unwrap();
    let entries: Vec<_> = set.entries().collect();
    assert_eq!(entries.len(), 258);
    assert_eq!(entries[0].link.volume, 2);
    assert_eq!(entries[257].link.entry_index, 257);
    assert_eq!(entries[257].link.index, 258);
    let mut output = Vec::new();
    set.write_entry(0, &mut output).unwrap();
    assert_eq!(output, b"second");
    assert!(matches!(
        set.write_entry(258, &mut output),
        Err(Error::EntryIndex(258))
    ));
}

#[test]
fn rejects_missing_duplicate_and_conflicting_volumes() {
    let links = [(1, 1), (2, 1)];
    let a = || open(fixture(1, &[(b"a", b"a")], &links, true), 1).unwrap();
    assert!(matches!(
        ArchiveSet::new(vec![a()]),
        Err(Error::MissingVolume { link: 1, volume: 2 })
    ));
    assert!(matches!(
        ArchiveSet::new(vec![a(), a()]),
        Err(Error::DuplicateVolume(1))
    ));
    let b = open(fixture(2, &[(b"b", b"b")], &[(1, 2), (2, 1)], true), 2).unwrap();
    assert!(matches!(
        ArchiveSet::new(vec![a(), b]),
        Err(Error::LinkConflict(0))
    ));
}

#[test]
fn reports_footer_disagreements_without_changing_volume_identity() {
    let bytes = fixture(1, &[(b"b", b"abc")], &[(2, 1)], true);
    let archive = open(bytes, 2).unwrap();
    assert_eq!(archive.entries().len(), 1);
    assert_eq!(
        archive.diagnostics().collect::<Vec<_>>(),
        [Diagnostic::FooterVolumeMismatch { slot: 2, footer: 1 }]
    );
    let mut bytes = fixture(1, &[(b"a", b"abc")], &[(1, 1)], true);
    let at = bytes.len() - 7;
    bytes[at..at + 2].copy_from_slice(&2u16.to_le_bytes());
    let archive = open(bytes, 1).unwrap();
    assert_eq!(
        archive.diagnostics().collect::<Vec<_>>(),
        [Diagnostic::FooterCountMismatch {
            entries: 1,
            footer: 2
        }]
    );
}

#[test]
fn bounds_pointer_tables_headers_and_data_before_allocating() {
    let good = fixture(1, &[(b"a", b"abc")], &[(1, 1)], true);
    for length in [0, 1, 2, 3, 5, 6, 255, 256, 511, 512, 527] {
        assert!(open(good[..length].to_vec(), 1).is_err(), "length {length}");
    }
    for (at, value) in [(512, 0), (512, 16), (512, u32::MAX), (516, u32::MAX)] {
        let mut bytes = good.clone();
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        assert!(matches!(open(bytes, 1), Err(Error::Entry { .. })));
    }
    for pointer in [0, 256, 1024, 0xffff_ff00] {
        let mut bytes = good.clone();
        set_pointer(&mut bytes, 1, pointer);
        assert!(open(bytes, 1).is_err());
    }
    let mut bytes = good.clone();
    bytes[257..259].copy_from_slice(&u16::MAX.to_le_bytes());
    assert!(matches!(open(bytes, 1), Err(Error::Entry { .. })));
    let mut bytes = good.clone();
    bytes[257..259].fill(0);
    assert!(matches!(open(bytes, 1), Err(Error::Entry { .. })));
    let mut bytes = good.clone();
    set_pointer(&mut bytes, 84, 512);
    bytes[257..259].copy_from_slice(&84u16.to_le_bytes());
    assert!(matches!(
        open(bytes, 1),
        Err(Error::Entry {
            reason: "sector pointer is outside the table",
            ..
        })
    ));
    let mut bytes = good.clone();
    set_pointer(&mut bytes, 83, 512);
    bytes[257..259].copy_from_slice(&83u16.to_le_bytes());
    assert_eq!(open(bytes, 1).unwrap().entry(0).unwrap().raw_name(), b"a");
    assert!(matches!(open(good, 0), Err(Error::Volume(0))));
}

#[test]
fn rejects_empty_unterminated_names_and_reports_invalid_footer_length() {
    for name in [b"".as_slice(), &[b'a'; 16]] {
        let mut bytes = fixture(1, &[(name, b"abc")], &[(1, 1)], true);
        if !name.is_empty() {
            bytes[512..516].copy_from_slice(&32u32.to_le_bytes());
        }
        assert!(matches!(open(bytes, 1), Err(Error::Entry { .. })));
    }
    let mut bytes = fixture(1, &[(b"a", b"abc")], &[(1, 1)], true);
    let at = bytes.len() - 12;
    bytes[at] = 15;
    let archive = open(bytes, 1).unwrap();
    assert_eq!(
        archive.diagnostics().collect::<Vec<_>>(),
        [Diagnostic::FooterLengthMismatch { footer: 15 }]
    );
}

#[test]
fn preserves_shared_pointers_and_overlapping_payloads() {
    let mut bytes = fixture(
        1,
        &[(b"a", &[b'x'; 300]), (b"b", b"abc")],
        &[(1, 1), (1, 2), (1, 1)],
        true,
    );
    // The first payload extends through the second header and into its data.
    bytes[516..520].copy_from_slice(&550u32.to_le_bytes());
    let mut archive = open(bytes, 1).unwrap();
    assert_eq!(archive.entry(0).unwrap().size, 550);
    assert_eq!(
        archive.entry(0).unwrap().offset,
        archive.entry(2).unwrap().offset
    );
    let mut first = Vec::new();
    let mut shared = Vec::new();
    archive.write_entry(0, &mut first).unwrap();
    archive.write_entry(2, &mut shared).unwrap();
    assert_eq!(first, shared);
    assert_eq!(&first[512..515], b"abc");
}

#[test]
fn accepts_long_headers_and_entry_ending_exactly_at_eof() {
    let name = vec![b'a'; 600];
    let mut bytes = fixture(1, &[(&name, b"abc")], &[(1, 1)], false);
    bytes.truncate(512 + 624 + 3);
    let archive = open(bytes, 1).unwrap();
    assert_eq!(archive.entry(0).unwrap().raw_name(), name);
    assert_eq!(archive.entry(0).unwrap().header_size, 624);
}

#[test]
fn rejects_data_in_footer_and_handles_short_reads_and_writer_errors() {
    let mut bytes = fixture(1, &[(b"a", b"abc")], &[(1, 1)], true);
    bytes[516..520].copy_from_slice(&225u32.to_le_bytes());
    assert!(matches!(open(bytes, 1), Err(Error::Entry { .. })));
    let bytes = fixture(1, &[(b"a", b"abc")], &[(1, 1)], false);
    let mut archive = open(bytes, 1).unwrap();
    archive.write_entry(0, &mut io::sink()).unwrap();
    struct Broken;
    impl io::Write for Broken {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::other("broken"))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    assert!(matches!(
        archive.write_entry(0, &mut Broken),
        Err(Error::Io(_))
    ));
    let _ = archive;
    // The source may shrink after indexing; copying must report a short read.
    let cursor = Cursor::new(fixture(1, &[(b"a", b"abc")], &[(1, 1)], false));
    struct Shrinking {
        cursor: Cursor<Vec<u8>>,
        shrunk: bool,
    }
    impl io::Read for Shrinking {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            if self.shrunk {
                return Ok(0);
            }
            io::Read::read(&mut self.cursor, out)
        }
    }
    impl Seek for Shrinking {
        fn seek(&mut self, at: SeekFrom) -> io::Result<u64> {
            if at == SeekFrom::Start(544) {
                self.shrunk = true;
            }
            self.cursor.seek(at)
        }
    }
    let mut archive = Archive::open(
        Shrinking {
            cursor,
            shrunk: false,
        },
        1,
    )
    .unwrap();
    assert!(matches!(
        archive.write_entry(0, &mut io::sink()),
        Err(Error::Entry { .. })
    ));
}

#[test]
fn malformed_byte_mutations_never_panic() {
    let good = fixture(1, &[(b"a", b"abc")], &[(1, 1)], true);
    for index in 0..good.len() {
        let mut bytes = good.clone();
        bytes[index] ^= 0xff;
        let _ = open(bytes, 1);
    }
}

#[test]
fn rejects_a_well_formed_header_hidden_inside_the_pointer_table() {
    let mut bytes = vec![0; 1024];
    set_pointer(&mut bytes, 0, 512);
    set_pointer(&mut bytes, 1, 768);
    set_pointer(&mut bytes, 2, 256);
    set_pointer(&mut bytes, 3, 1024);
    bytes[512..515].copy_from_slice(&[1, 2, 0]);
    for at in [256, 768] {
        bytes[at..at + 4].copy_from_slice(&32u32.to_le_bytes());
        bytes[at + 4..at + 8].copy_from_slice(&3u32.to_le_bytes());
        bytes[at + 16..at + 18].copy_from_slice(b"a\0");
        bytes[at + 32..at + 35].copy_from_slice(b"abc");
    }
    assert!(matches!(
        open(bytes.clone(), 1),
        Err(Error::Entry {
            link: 0,
            reason: "entry header lies outside the payload"
        })
    ));
    set_pointer(&mut bytes, 2, 768);
    assert_eq!(open(bytes, 1).unwrap().entry(0).unwrap().raw_name(), b"a");
}

#[test]
fn rejects_one_global_index_owned_by_two_different_volumes() {
    let a = open(fixture(1, &[(b"a", b"one")], &[(1, 1)], true), 1).unwrap();
    let b = open(fixture(2, &[(b"b", b"two")], &[(2, 1)], true), 2).unwrap();
    assert!(matches!(
        ArchiveSet::new(vec![a, b]),
        Err(Error::LinkConflict(0))
    ));
}

#[test]
fn rejects_hole_record_disagreement_in_either_volume() {
    let full = [(1, 1), (2, 1)];
    for hole_in_a in [true, false] {
        let a_links = if hole_in_a { [(1, 1), (0, 0)] } else { full };
        let b_links = if hole_in_a { full } else { [(0, 0), (2, 1)] };
        let a = open(fixture(1, &[(b"a", b"one")], &a_links, true), 1).unwrap();
        let b = open(fixture(2, &[(b"b", b"two")], &b_links, true), 2).unwrap();
        assert!(
            matches!(ArchiveSet::new(vec![a, b]), Err(Error::LinkConflict(_))),
            "hole in A: {hole_in_a}"
        );
    }
}

#[test]
fn accepts_identical_link_records_with_different_zero_padding_lengths() {
    let full = [(1, 1), (2, 1)];
    let a = open(fixture(1, &[(b"a", b"one")], &full, true), 1).unwrap();
    let mut padded = vec![(0, 0); 86];
    padded[..2].copy_from_slice(&full);
    let b = open(fixture(2, &[(b"b", b"two")], &padded, true), 2).unwrap();
    assert_eq!(ArchiveSet::new(vec![a, b]).unwrap().entries().len(), 2);
}

#[test]
fn rejects_a_supplied_volume_that_no_link_references() {
    let links = [(1, 1), (2, 1)];
    let a = || open(fixture(1, &[(b"a", b"one")], &links, true), 1).unwrap();
    let b = || open(fixture(2, &[(b"b", b"two")], &links, true), 2).unwrap();
    let c = open(fixture(3, &[], &links, true), 3).unwrap();
    let error = ArchiveSet::new(vec![a(), b(), c]).unwrap_err();
    assert!(matches!(error, Error::UnreferencedVolume(3)), "{error}");
    assert_eq!(ArchiveSet::new(vec![a(), b()]).unwrap().entries().len(), 2);
}

#[test]
fn dense_ordinals_support_random_access_and_writes_across_three_volumes() {
    let links = [
        (0, 42),
        (3, 2),
        (0, u16::MAX),
        (1, 1),
        (2, 2),
        (3, 1),
        (0, 123),
        (1, 2),
        (2, 1),
        (3, 2),
        (0, 7),
    ];
    let records = [
        [
            (b"a1".as_slice(), b"a-first".as_slice()),
            (b"a2", b"a-second"),
        ],
        [
            (b"b1".as_slice(), b"b-first".as_slice()),
            (b"b2", b"b-second"),
        ],
        [
            (b"c1".as_slice(), b"c-first".as_slice()),
            (b"c2", b"c-second"),
        ],
    ];
    let expected_links: Vec<_> = links
        .iter()
        .enumerate()
        .filter(|(_, link)| link.0 != 0)
        .collect();
    let mut archives = Vec::new();
    for volume in [2, 3, 1] {
        let mut archive = open(
            fixture(volume, &records[usize::from(volume - 1)], &links, true),
            volume,
        )
        .unwrap();
        let local: Vec<_> = expected_links
            .iter()
            .copied()
            .filter(|(_, link)| link.0 == volume)
            .collect();
        assert_eq!(archive.entries().len(), local.len());
        assert_eq!(archive.links().count(), expected_links.len());
        for ordinal in (0..local.len()).rev() {
            let (raw_index, &(slot, pointer)) = local[ordinal];
            let entry = archive.entry(ordinal).unwrap();
            assert_eq!(entry, archive.entries().nth(ordinal).unwrap());
            assert_eq!(
                (entry.link.index, entry.link.volume, entry.link.entry_index),
                (raw_index, slot, pointer)
            );
            assert_eq!(
                entry.raw_name(),
                records[usize::from(slot - 1)][usize::from(pointer - 1)].0
            );
            let mut data = Vec::new();
            archive.write_entry(ordinal, &mut data).unwrap();
            assert_eq!(
                data,
                records[usize::from(slot - 1)][usize::from(pointer - 1)].1
            );
        }
        assert!(archive.entry(local.len()).is_none());
        assert!(matches!(
            archive.write_entry(local.len(), &mut io::sink()),
            Err(Error::EntryIndex(_))
        ));
        archives.push(archive);
    }
    let mut set = ArchiveSet::new(archives).unwrap();
    assert_eq!(set.entries().len(), expected_links.len());
    for ordinal in [6, 0, 4, 2, 1, 5, 3] {
        let (raw_index, &(volume, pointer)) = expected_links[ordinal];
        let entry = set.entry(ordinal).unwrap();
        assert_eq!(entry, set.entries().nth(ordinal).unwrap());
        assert_eq!(
            entry,
            set.entries()
                .rev()
                .nth(expected_links.len() - ordinal - 1)
                .unwrap()
        );
        assert_eq!(
            (entry.link.index, entry.link.volume, entry.link.entry_index),
            (raw_index, volume, pointer)
        );
        assert_eq!(
            entry.raw_name(),
            records[usize::from(volume - 1)][usize::from(pointer - 1)].0
        );
        let mut data = Vec::new();
        set.write_entry(ordinal, &mut data).unwrap();
        assert_eq!(
            data,
            records[usize::from(volume - 1)][usize::from(pointer - 1)].1
        );
    }
    assert!(set.entry(expected_links.len()).is_none());
    assert!(matches!(
        set.write_entry(expected_links.len(), &mut io::sink()),
        Err(Error::EntryIndex(_))
    ));
}

#[test]
fn accepts_dirty_middle_and_tail_holes_with_different_padding_lengths() {
    let first = [(0, 1), (1, 1), (0, 0x1234), (2, 1), (0, u16::MAX)];
    let mut second = vec![(0, 0x9876); 86];
    second[..5].copy_from_slice(&[(0, 0xabcd), (1, 1), (0, 0x5678), (2, 1), (0, 2)]);
    for reverse in [false, true] {
        let a = open(fixture(1, &[(b"a", b"one")], &first, true), 1).unwrap();
        let b = open(fixture(2, &[(b"b", b"two")], &second, true), 2).unwrap();
        assert_eq!(a.links().collect::<Vec<_>>(), b.links().collect::<Vec<_>>());
        let mut set = ArchiveSet::new(if reverse { vec![b, a] } else { vec![a, b] }).unwrap();
        assert_eq!(
            set.entries()
                .map(|entry| entry.link.index)
                .collect::<Vec<_>>(),
            [1, 3]
        );
        for (ordinal, payload) in [(1, b"two"), (0, b"one")] {
            let mut data = Vec::new();
            set.write_entry(ordinal, &mut data).unwrap();
            assert_eq!(data, payload);
        }
    }
}

#[test]
fn accepts_the_largest_u16_pointer_with_a_complete_table() {
    let link_start = ((usize::from(u16::MAX) + 2) * 3).next_multiple_of(256);
    let data_start = link_start + 256;
    let mut bytes = vec![0; data_start + 32];
    set_pointer(&mut bytes, 0, link_start);
    set_pointer(&mut bytes, 1, data_start);
    set_pointer(&mut bytes, usize::from(u16::MAX), data_start);
    bytes[link_start..link_start + 3].copy_from_slice(&[1, 255, 255]);
    bytes[data_start] = 32;
    bytes[data_start + 16] = b'a';
    let mut archive = open(bytes, 1).unwrap();
    let entry = archive.entry(0).unwrap();
    assert_eq!(entry.link.entry_index, u16::MAX);
    assert_eq!(entry.raw_name(), b"a");
    archive.write_entry(0, &mut io::sink()).unwrap();
}
