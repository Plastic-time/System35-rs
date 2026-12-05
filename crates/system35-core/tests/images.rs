use system35_core::image::{self, Error, MAX_HEIGHT, MAX_WIDTH, Rgb};

fn fixture(width: u32, height: u32, stream: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0; 816];
    bytes[..8].copy_from_slice(&[b'P', b'M', 1, 0, 48, 0, 8, 0]);
    bytes[10..12].copy_from_slice(&0xffff_u16.to_le_bytes());
    bytes[24..28].copy_from_slice(&width.to_le_bytes());
    bytes[28..32].copy_from_slice(&height.to_le_bytes());
    bytes[32..36].copy_from_slice(&816_u32.to_le_bytes());
    bytes[36..40].copy_from_slice(&48_u32.to_le_bytes());
    for (index, rgb) in bytes[48..816].as_chunks_mut::<3>().0.iter_mut().enumerate() {
        rgb.copy_from_slice(&[index as u8, (255 - index) as u8, (index / 2) as u8]);
    }
    bytes.extend_from_slice(stream);
    bytes
}

#[test]
fn literals_preserve_signed_origin_and_full_rgb_palette() {
    let mut bytes = fixture(3, 1, &[0, 17, 247]);
    bytes[16..20].copy_from_slice(&(-200_i32).to_le_bytes());
    bytes[20..24].copy_from_slice(&(-1_i32).to_le_bytes());
    bytes[10..12].copy_from_slice(&0x2040_u16.to_le_bytes());
    let image = image::decode(&bytes).unwrap();
    assert_eq!((image.header.x, image.header.y), (-200, -1));
    assert_eq!((image.header.width, image.header.height), (3, 1));
    assert_eq!(image.header.palette_mask, 0x2040);
    assert_eq!(image.pixels, [0, 17, 247]);
    assert_eq!(
        image.palette[17],
        Rgb {
            red: 17,
            green: 238,
            blue: 8
        }
    );
    assert_eq!(
        image.palette[255],
        Rgb {
            red: 255,
            green: 0,
            blue: 127
        }
    );
}

#[test]
fn escaped_indices_follow_the_native_eight_bit_mapping() {
    let stream: Vec<_> = (0xf8..=0xff).flat_map(|v| [0xf8, v]).collect();
    let image = image::decode(&fixture(8, 1, &stream)).unwrap();
    assert_eq!(
        image.pixels,
        [0xf8, 0xf9, 0xfa, 0xfb, 0xfc, 0xfd, 0xfe, 0xf6]
    );
}

#[test]
fn solid_and_alternating_runs_have_different_count_biases() {
    let image = image::decode(&fixture(10, 1, &[0xfd, 0, 0xff, 0xfc, 0, 7, 0xff])).unwrap();
    assert_eq!(
        image.pixels,
        [0xf6, 0xf6, 0xf6, 0xf6, 7, 0xf6, 7, 0xf6, 7, 0xf6]
    );
}

#[test]
fn row_copies_use_the_same_column_one_or_two_rows_back() {
    let image = image::decode(&fixture(
        8,
        3,
        &[1, 2, 3, 4, 5, 6, 7, 8, 9, 0xff, 0, 0xfd, 0, 20, 21, 0xfe, 4],
    ))
    .unwrap();
    assert_eq!(
        image.pixels,
        [
            1, 2, 3, 4, 5, 6, 7, 8, 9, 2, 3, 4, 20, 20, 20, 20, 21, 2, 3, 4, 5, 6, 7, 8,
        ]
    );
}

#[test]
fn unused_jump_table_entries_consume_only_the_command_byte() {
    let image = image::decode(&fixture(1, 1, &[0xf9, 0xfa, 0xfb, 0xf8, 0xfc])).unwrap();
    assert_eq!(image.pixels, [0xfc]);
    assert!(matches!(
        image::decode(&fixture(1, 1, &[0xf9, 0xfa, 0xfb])),
        Err(Error::Truncated {
            offset: 819,
            needed: 1
        })
    ));
}

#[test]
fn largest_run_lengths_fit_the_bounded_surface() {
    let image = image::decode(&fixture(516, 1, &[0xfc, 255, 5, 6])).unwrap();
    assert_eq!(image.pixels, [5, 6].repeat(258));
    let image = image::decode(&fixture(259, 1, &[0xfd, 255, 7])).unwrap();
    assert_eq!(image.pixels, vec![7; 259]);
    let image = image::decode(&fixture(258, 3, &[0xfd, 254, 7, 0xff, 255, 0xfe, 255])).unwrap();
    assert_eq!(image.pixels, vec![7; 258 * 3]);
}

#[test]
fn every_truncated_prefix_returns_a_typed_error() {
    let bytes = fixture(6, 3, &[0xfc, 0, 1, 2, 0xff, 3, 0xfe, 3]);
    for end in 0..bytes.len() {
        assert!(
            matches!(image::decode(&bytes[..end]), Err(Error::Truncated { .. })),
            "prefix {end}"
        );
    }
    assert_eq!(image::decode(&bytes).unwrap().pixels, [1, 2].repeat(9));
    for stream in [
        &[0xf8][..],
        &[0xfd][..],
        &[0xfd, 0][..],
        &[0xfc][..],
        &[0xfc, 0][..],
        &[0xfc, 0, 7][..],
    ] {
        assert!(matches!(
            image::decode(&fixture(6, 1, stream)),
            Err(Error::Truncated { .. })
        ));
    }
}

#[test]
fn a_run_cannot_cross_a_row_even_when_the_buffer_has_room() {
    for stream in [&[0xfd, 0, 1][..], &[0xfc, 0, 1, 2][..]] {
        assert!(matches!(
            image::decode(&fixture(3, 2, stream)),
            Err(Error::InvalidStream {
                offset: 816,
                reason: "run crosses a row boundary"
            })
        ));
    }
    for command in [0xfe, 0xff] {
        assert!(matches!(
            image::decode(&fixture(3, 2, &[1, 2, 3, 1, command, 0])),
            Err(Error::InvalidStream {
                offset: 820,
                reason: "run crosses a row boundary"
            })
        ));
    }
}

#[test]
fn copies_before_available_rows_fail_instead_of_reading_zero_fill() {
    for (width, height, stream, offset) in [
        (3, 1, vec![0xff, 0], 816),
        (3, 1, vec![0xfe, 0], 816),
        (3, 2, vec![1, 2, 3, 0xfe, 0], 819),
    ] {
        assert!(
            matches!(image::decode(&fixture(width, height, &stream)), Err(Error::InvalidStream { offset: at, reason: "row copy precedes the first decoded row" }) if at == offset)
        );
    }
}

#[test]
fn dimensions_are_checked_before_reading_or_allocating_pixels() {
    for (width, height) in [(0, 1), (1, 0)] {
        assert!(matches!(
            image::decode(&fixture(width, height, &[])),
            Err(Error::InvalidHeader("empty image"))
        ));
    }
    for (width, height) in [
        (MAX_WIDTH + 1, 1),
        (1, MAX_HEIGHT + 1),
        (u32::MAX, u32::MAX),
    ] {
        let bytes = fixture(width, height, &[]);
        assert!(
            matches!(image::decode(&bytes[..48]), Err(Error::Limit { width: w, height: h }) if (w,h) == (width,height))
        );
    }
    let stream: Vec<_> = (0..400)
        .flat_map(|_| [0xfd, 255, 7, 0xfd, 255, 7, 0xfd, 118, 7])
        .collect();
    assert_eq!(
        image::decode(&fixture(MAX_WIDTH, MAX_HEIGHT, &stream))
            .unwrap()
            .pixels,
        vec![7; image::MAX_PIXELS]
    );
}

#[test]
fn unsupported_formats_and_header_features_fail_explicitly() {
    assert!(matches!(
        image::decode(b"BM"),
        Err(Error::Signature([b'B', b'M']))
    ));
    for (at, value) in [
        (2, 2),
        (4, 47),
        (6, 16),
        (7, 8),
        (8, 1),
        (9, 1),
        (12, 1),
        (40, 1),
    ] {
        let mut bytes = fixture(1, 1, &[7]);
        bytes[at] = value;
        let error = image::decode(&bytes).unwrap_err();
        assert!(match at {
            2 => matches!(error, Error::Version(2)),
            4 => matches!(error, Error::HeaderSize(47)),
            6 => matches!(error, Error::Depth(16)),
            _ => matches!(error, Error::UnsupportedFeatures),
        });
    }
}

#[test]
fn data_offsets_cannot_alias_header_or_palette() {
    for (at, value) in [
        (32, 47_u32),
        (36, 47),
        (32, 48),
        (32, 815),
        (36, u32::MAX),
        (32, u32::MAX),
    ] {
        let mut bytes = fixture(1, 1, &[7]);
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        assert!(matches!(
            image::decode(&bytes),
            Err(Error::InvalidHeader(_)) | Err(Error::Truncated { .. })
        ));
    }
}

#[test]
fn streams_before_the_palette_cannot_borrow_palette_bytes() {
    let template = fixture(1, 1, &[7]);
    let mut bytes = template[..48].to_vec();
    bytes[32..36].copy_from_slice(&48_u32.to_le_bytes());
    bytes[36..40].copy_from_slice(&49_u32.to_le_bytes());
    bytes.push(7);
    bytes.extend_from_slice(&template[48..816]);
    assert_eq!(image::decode(&bytes).unwrap().pixels, [7]);
    bytes[24..28].copy_from_slice(&2_u32.to_le_bytes());
    assert!(matches!(
        image::decode(&bytes),
        Err(Error::Truncated {
            offset: 49,
            needed: 1
        })
    ));
}

#[test]
fn palette_mask_zero_keeps_the_file_palette_for_the_caller() {
    let mut bytes = fixture(1, 1, &[7]);
    bytes[10..12].fill(0);
    bytes.extend_from_slice(&[0xf8]);
    let image = image::decode(&bytes).unwrap();
    assert_eq!(image.header.palette_mask, 0);
    assert_eq!(
        image.palette[7],
        Rgb {
            red: 7,
            green: 248,
            blue: 3
        }
    );
    assert_eq!(image.pixels, [7]);
}
