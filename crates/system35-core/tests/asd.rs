use system35_core::asd::{self, Error, Save, State, WriteArray};

fn fixture() -> Vec<u8> {
    let mut variables = vec![0; asd::VARIABLES];
    variables[22] = 2;
    let mut strings = vec![[0; asd::STRING_WIDTH]; asd::STRING_COUNT];
    strings[0][..5].copy_from_slice(b"a\0bcd");
    let arrays = [
        WriteArray {
            slot: 1,
            words: &[1, 2, 3],
        },
        WriteArray {
            slot: 10,
            words: &[],
        },
    ];
    // Local call 0x9c, then page call to page 13 at 0x148f.
    let stack = [
        0, 0, 0x9c, 0, 0, 0, 0xee, 0, 0, 1, 0, 13, 0, 0, 0, 0x8f, 0x14, 0, 0, 0xff,
    ];
    State {
        title: b"synthetic",
        page: 34,
        pc: 0xbf,
        variables: &variables,
        graphics: &[0; asd::GRAPHICS_BYTES],
        strings: &strings,
        arrays: &arrays,
        stack_state: [1, 1, 0, 0, 0],
        stack: &stack,
    }
    .encode()
    .unwrap()
}
fn put(bytes: &mut [u8], at: usize, n: u32) {
    bytes[at..at + 4].copy_from_slice(&n.to_le_bytes());
}

#[test]
fn fixed_offsets_headers_counts_and_unterminated_string_tails() {
    let bytes = fixture();
    let saved = Save::read(&bytes).unwrap();
    assert_eq!(saved.page, 34);
    assert_eq!(saved.pc, 0xbf);
    assert_eq!(saved.variable_offset, 272);
    assert_eq!(&saved.variables[44..46], &[2, 0]);
    assert_eq!(&bytes[19908..19916], &[0x88, 0x13, 0, 0, 50, 0, 0, 0]);
    assert_eq!(&saved.strings[..5], b"a\0bcd");
    assert_eq!(saved.arrays[0].offset, 269972);
    assert_eq!(saved.arrays[0].bytes, [1, 0, 2, 0, 3, 0]);
    assert_eq!(saved.arrays[1].slot, 10);
    assert!(saved.arrays[1].bytes.is_empty());
    assert_eq!(saved.stack.len(), 20);
    assert_eq!(saved.stack_state, [1, 1, 0, 0, 0]);
}

#[test]
fn every_truncation_is_an_error_and_old_file_tails_are_permitted() {
    let mut bytes = fixture();
    for end in 0..bytes.len() {
        assert!(Save::read(&bytes[..end]).is_err(), "length {end}");
    }
    bytes.extend([0xa5; 37]);
    assert!(Save::read(&bytes).is_ok());
    bytes[0] = 0xff;
    assert!(
        Save::read(&bytes).is_ok(),
        "native checks version, not the identifier"
    );
    put(&mut bytes, 92, 3);
    assert!(matches!(Save::read(&bytes), Err(Error::Version(3))));
}

#[test]
fn malformed_offsets_dimensions_counts_and_overlaps_are_bounded() {
    let original = fixture();
    for (at, n) in [
        (128, 0),
        (144, u32::MAX),
        (148, 16384),
        (152, 256),
        (156, u32::MAX),
        (256, 8193),
        (19908, 5001),
        (19912, 49),
        (269928, 257),
        (269924, 4),
        (269940, 256),
        (269944, 65536),
        (269948, 269924),
        (269948, u32::MAX),
        (269956, 1),
        (269964, 269971),
    ] {
        let mut bytes = original.clone();
        put(&mut bytes, at, n);
        assert!(Save::read(&bytes).is_err(), "offset {at}, value {n}");
    }
}

#[test]
fn overlapping_blocks_are_rejected_even_when_the_embedded_block_is_valid() {
    let mut bytes = fixture();
    // An empty array block is independently valid inside the zeroed scalar
    // payload. Only the outer block-disjointness check can reject this alias.
    let inside_variables = 512u32;
    bytes[512..528].fill(0);
    put(&mut bytes, 160, inside_variables);
    put(&mut bytes, 164, 16);
    assert_eq!(
        Save::read(&bytes).unwrap_err(),
        Error::Bounds("overlapping blocks")
    );
}

#[test]
fn malformed_stack_lengths_tags_and_counters_are_rejected() {
    let original = fixture();
    let t = u32::from_le_bytes(original[168..172].try_into().unwrap()) as usize;
    for (at, value) in [
        (t, 11),
        (t + 16, 2),
        (t + 18, 0),
        (t + 22, 1),
        (t + 24, 1),
        (t + 26, 8193),
        (t + 42 + 6, 0xfe),
        (t + 42 + 11, 0),
        (t + 42 + 19, 0xdd),
    ] {
        let mut bytes = original.clone();
        bytes[at] = (value & 255) as u8;
        if value > 255 {
            bytes[at + 1] = (value >> 8) as u8;
        }
        assert!(Save::read(&bytes).is_err(), "offset {at}");
    }
}

#[test]
fn supplied_native_save_reencodes_byte_for_byte() {
    let Some(path) = std::env::var_os("SYSTEM35_NATIVE_SAVE") else {
        eprintln!("SKIP native ASD: SYSTEM35_NATIVE_SAVE is not set");
        return;
    };
    let bytes = std::fs::read(path).unwrap();
    let saved = Save::read(&bytes).unwrap();
    assert_eq!(bytes.len(), 318466);
    assert_eq!((saved.page, saved.pc), (34, 0xbf));
    let variables: Vec<_> = saved
        .variables
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .collect();
    let strings = saved.strings.as_chunks::<50>().0.to_vec();
    let arrays: Vec<Vec<u16>> = saved
        .arrays
        .iter()
        .map(|a| {
            a.bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .collect()
        })
        .collect();
    let arrays: Vec<_> = arrays
        .iter()
        .zip(&saved.arrays)
        .map(|(words, a)| WriteArray {
            slot: a.slot,
            words,
        })
        .collect();
    let encoded = State {
        title: &bytes[96..128],
        page: saved.page,
        pc: saved.pc,
        variables: &variables,
        graphics: saved.graphics.try_into().unwrap(),
        strings: &strings,
        arrays: &arrays,
        stack_state: saved.stack_state,
        stack: saved.stack,
    }
    .encode()
    .unwrap();
    assert_eq!(encoded, bytes);
}
