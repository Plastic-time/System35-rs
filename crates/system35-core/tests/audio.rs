use std::io::{self, Cursor, Read, Seek, SeekFrom};
use system35_core::audio::cue::{CueSheet, MAX_CUE_BYTES, RawTrackReader, SECTOR_BYTES};
use system35_core::audio::wav;
use system35_core::audio::{self, Error, MAX_PCM_BYTES, MAX_SOURCE_BYTES, Pcm};

fn wave(channels: u16, bits: u16, data: &[u8]) -> Vec<u8> {
    let mut bytes = header(channels, bits, data.len() as u32).to_vec();
    bytes.extend_from_slice(data);
    if !data.len().is_multiple_of(2) {
        bytes.push(0);
    }
    bytes
}

fn header(channels: u16, bits: u16, length: u32) -> [u8; 44] {
    let mut bytes = [0; 44];
    bytes[..4].copy_from_slice(b"RIFF");
    bytes[4..8].copy_from_slice(&(36 + length + (length & 1)).to_le_bytes());
    bytes[8..16].copy_from_slice(b"WAVEfmt ");
    bytes[16..20].copy_from_slice(&16_u32.to_le_bytes());
    bytes[20..22].copy_from_slice(&1_u16.to_le_bytes());
    bytes[22..24].copy_from_slice(&channels.to_le_bytes());
    bytes[24..28].copy_from_slice(&22_050_u32.to_le_bytes());
    let align = channels * bits / 8;
    bytes[28..32].copy_from_slice(&(22_050 * u32::from(align)).to_le_bytes());
    bytes[32..34].copy_from_slice(&align.to_le_bytes());
    bytes[34..36].copy_from_slice(&bits.to_le_bytes());
    bytes[36..40].copy_from_slice(b"data");
    bytes[40..44].copy_from_slice(&length.to_le_bytes());
    bytes
}

#[test]
fn wave_preserves_unsigned_eight_and_signed_sixteen_bit_bytes() {
    for (channels, bits, bytes) in [
        (1, 8, vec![0, 127, 128, 255]),
        (1, 16, vec![0, 128, 255, 127]),
        (2, 16, vec![0x34, 0x12, 0xcc, 0xff]),
    ] {
        let decoded = wav::decode(&wave(channels, bits, &bytes)).unwrap();
        assert_eq!(decoded.data, bytes);
        assert_eq!(
            (
                decoded.sample_rate,
                decoded.channels,
                decoded.bits_per_sample
            ),
            (22_050, channels, bits)
        );
        assert_eq!(
            decoded.frame_count(),
            bytes.len() as u64 / u64::from(channels * bits / 8)
        );
        assert_eq!(
            decoded.metadata(),
            wav::metadata(&wave(channels, bits, &bytes)).unwrap()
        );
    }
}

#[test]
fn wave_supports_other_integer_depths_without_conversion() {
    for (bits, data) in [(24, vec![1, 2, 128]), (32, vec![1, 2, 3, 128])] {
        assert_eq!(wav::decode(&wave(1, bits, &data)).unwrap().data, data);
    }
}

#[test]
fn duration_counts_frames_and_truncates_whole_milliseconds() {
    let pcm = wav::decode(&wave(2, 16, &vec![0; 22_050 * 4 + 4])).unwrap();
    assert_eq!(pcm.frame_count(), 22_051);
    assert_eq!(pcm.duration_ms(), 1000);
    assert_eq!(pcm.duration().as_nanos(), 1_000_045_351);
}

#[test]
fn wave_checks_all_truncations_and_declared_sizes() {
    let bytes = wave(1, 8, &[1, 2, 3, 4]);
    for length in 0..bytes.len() {
        assert!(wav::decode(&bytes[..length]).is_err(), "length={length}");
    }
    let mut bad = bytes.clone();
    bad[40..44].copy_from_slice(&1000_u32.to_le_bytes());
    assert!(matches!(wav::decode(&bad), Err(Error::Truncated { .. })));
    let mut bad = bytes;
    bad[4..8].copy_from_slice(&3_u32.to_le_bytes());
    assert!(matches!(wav::decode(&bad), Err(Error::Malformed(_))));
}

#[test]
fn wave_rejects_malformed_and_unsupported_formats() {
    for (offset, bytes) in [
        (0, b"NOPE".as_slice()),
        (20, &[3, 0]),
        (22, &[0, 0]),
        (24, &[0, 0, 0, 0]),
        (28, &[1, 0, 0, 0]),
        (32, &[0, 0]),
        (34, &[12, 0]),
    ] {
        let mut bad = wave(1, 8, &[1, 2]);
        bad[offset..offset + bytes.len()].copy_from_slice(bytes);
        assert!(wav::decode(&bad).is_err(), "offset={offset}");
    }
    assert!(matches!(
        wav::decode(&wave(2, 16, &[1, 2])),
        Err(Error::Malformed(_))
    ));
}

#[test]
fn wave_accepts_common_writer_variants() {
    // A missing pad byte after the last odd chunk.
    let mut unpadded = wave(1, 8, &[1, 2, 3]);
    unpadded.pop();
    let size = unpadded.len() as u32 - 8;
    unpadded[4..8].copy_from_slice(&size.to_le_bytes());
    assert_eq!(wav::decode(&unpadded).unwrap().data, [1, 2, 3]);
    // Sizes a streaming writer never filled in.
    let mut streaming = wave(1, 8, &[1, 2, 3, 4]);
    streaming[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    streaming[40..44].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(wav::decode(&streaming).unwrap().data, [1, 2, 3, 4]);
    streaming[4..8].copy_from_slice(&0_u32.to_le_bytes());
    assert_eq!(wav::decode(&streaming).unwrap().data, [1, 2, 3, 4]);
    // WAVE_FORMAT_EXTENSIBLE with the integer PCM subtype.
    let plain = wave(2, 16, &[1, 2, 3, 4]);
    let mut extensible = plain[..12].to_vec();
    extensible.extend_from_slice(b"fmt ");
    extensible.extend_from_slice(&40_u32.to_le_bytes());
    extensible.extend_from_slice(&0xfffe_u16.to_le_bytes());
    extensible.extend_from_slice(&plain[22..36]);
    extensible.extend_from_slice(&22_u16.to_le_bytes());
    extensible.extend_from_slice(&16_u16.to_le_bytes());
    extensible.extend_from_slice(&3_u32.to_le_bytes());
    extensible.extend_from_slice(&[
        1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
    ]);
    extensible.extend_from_slice(&plain[36..]);
    let size = extensible.len() as u32 - 8;
    extensible[4..8].copy_from_slice(&size.to_le_bytes());
    let pcm = wav::decode(&extensible).unwrap();
    assert_eq!((pcm.channels, pcm.bits_per_sample), (2, 16));
    assert_eq!(pcm.data, [1, 2, 3, 4]);
    // An IEEE float subtype is still refused.
    extensible[44] = 3;
    assert!(matches!(
        wav::decode(&extensible),
        Err(Error::Unsupported(_))
    ));
}

#[test]
fn wave_chunk_walks_are_bounded() {
    let original = wave(1, 8, &[1, 2]);
    let mut bytes = original[..36].to_vec();
    for _ in 0..wav::MAX_CHUNKS {
        bytes.extend_from_slice(b"JUNK\0\0\0\0");
    }
    bytes.extend_from_slice(&original[36..]);
    let size = bytes.len() as u32 - 8;
    bytes[4..8].copy_from_slice(&size.to_le_bytes());
    assert!(matches!(wav::decode(&bytes), Err(Error::Limit { .. })));
}

#[test]
fn wave_skips_padded_chunks_and_rejects_duplicate_data() {
    let original = wave(1, 8, &[17, 29]);
    let mut padded = original[..36].to_vec();
    padded.extend_from_slice(b"JUNK\x01\0\0\0x\0");
    padded.extend_from_slice(&original[36..]);
    let size = padded.len() as u32 - 8;
    padded[4..8].copy_from_slice(&size.to_le_bytes());
    assert_eq!(wav::decode(&padded).unwrap().data, [17, 29]);
    padded.extend_from_slice(b"data\0\0\0\0");
    let size = padded.len() as u32 - 8;
    padded[4..8].copy_from_slice(&size.to_le_bytes());
    assert!(matches!(
        wav::decode(&padded),
        Err(Error::Malformed("duplicate WAVE data"))
    ));
}

/// Reports a large real range without materializing it. Payload reads are an
/// error, proving oversized declarations are rejected before output allocation.
struct HeaderOnly {
    header: [u8; 44],
    length: u64,
    position: u64,
}
impl Read for HeaderOnly {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        assert!(self.position < 44, "payload read before the size check");
        let count = out.len().min(44 - self.position as usize);
        out[..count]
            .copy_from_slice(&self.header[self.position as usize..self.position as usize + count]);
        self.position += count as u64;
        Ok(count)
    }
}
impl Seek for HeaderOnly {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.position = match from {
            SeekFrom::Start(value) => value,
            SeekFrom::End(0) => self.length,
            _ => panic!("unexpected seek"),
        };
        Ok(self.position)
    }
}

#[test]
fn wave_pcm_limit_accepts_maximum_and_refuses_maximum_plus_one_before_allocation() {
    let mut exact = HeaderOnly {
        header: header(1, 8, MAX_PCM_BYTES as u32),
        length: 44 + MAX_PCM_BYTES,
        position: 0,
    };
    assert_eq!(
        wav::inspect(&mut exact, MAX_PCM_BYTES).unwrap().data_len,
        MAX_PCM_BYTES
    );
    let length = MAX_PCM_BYTES + 1;
    let mut over = HeaderOnly {
        header: header(1, 8, length as u32),
        length: 44 + length + 1,
        position: 0,
    };
    assert!(
        matches!(wav::read(&mut over, MAX_PCM_BYTES), Err(Error::Limit { actual, maximum, .. }) if actual == length && maximum == MAX_PCM_BYTES)
    );
    let mut small = Cursor::new(wave(1, 8, &[1, 2]));
    assert_eq!(wav::read(&mut small, 2).unwrap().data, [1, 2]);
    assert!(matches!(wav::read(&mut small, 1), Err(Error::Limit { .. })));
}

#[test]
fn wave_source_limit_is_checked_without_reading_a_header() {
    let mut reader = HeaderOnly {
        header: header(1, 8, 0),
        length: MAX_SOURCE_BYTES + 1,
        position: 0,
    };
    assert!(matches!(
        wav::inspect(&mut reader, MAX_PCM_BYTES),
        Err(Error::Limit {
            resource: "source bytes",
            ..
        })
    ));
    reader.length = MAX_SOURCE_BYTES;
    assert_eq!(
        wav::inspect(&mut reader, MAX_PCM_BYTES).unwrap().data_len,
        0
    );
}

fn cue() -> CueSheet {
    CueSheet::parse("FILE \"disc.bin\" BINARY\nTRACK 01 MODE1/2352\nINDEX 01 00:00:00\nTRACK 02 AUDIO\nINDEX 01 00:00:01\nTRACK 03 AUDIO\nINDEX 00 00:00:02\nINDEX 01 00:00:03\n").unwrap()
}

fn raw() -> Vec<u8> {
    let mut bytes = vec![0xaa; SECTOR_BYTES as usize];
    for sector in 1..=3_i16 {
        for _ in 0..588 {
            bytes.extend_from_slice(&[sector.to_le_bytes(), (-sector).to_le_bytes()].concat());
        }
    }
    bytes
}

#[test]
fn cue_tracks_use_physical_numbers_and_index_one_boundaries() {
    let sheet = cue();
    assert_eq!(sheet.track(3).unwrap().index(0), Some(2));
    assert_eq!(
        sheet.track_range(2, raw().len() as u64).unwrap(),
        (2352, 4704)
    );
    assert!(matches!(
        RawTrackReader::new(Cursor::new(raw()), &sheet, 1),
        Err(Error::DataTrack(1))
    ));
    assert!(matches!(sheet.track(4), Err(Error::MissingTrack(4))));
    let pcm = RawTrackReader::new(Cursor::new(raw()), &sheet, 2)
        .unwrap()
        .decode(MAX_PCM_BYTES)
        .unwrap();
    assert_eq!(pcm.data, raw()[2352..7056]);
    assert_eq!(&pcm.data[..4], &[1, 0, 255, 255]);
    assert_eq!(
        (
            pcm.sample_rate,
            pcm.channels,
            pcm.bits_per_sample,
            pcm.frame_count()
        ),
        (44_100, 2, 16, 1176)
    );
}

#[test]
fn raw_reader_clamps_reads_and_seeks_to_the_selected_track() {
    let mut reader = RawTrackReader::new(Cursor::new(raw()), &cue(), 3).unwrap();
    assert_eq!(reader.byte_len(), 2352);
    assert_eq!(reader.seek(SeekFrom::End(-4)).unwrap(), 2348);
    let mut end = [0; 8];
    assert_eq!(reader.read(&mut end).unwrap(), 4);
    assert_eq!(&end[..4], &[3, 0, 253, 255]);
    assert_eq!(reader.read(&mut end).unwrap(), 0);
    assert!(reader.seek(SeekFrom::Current(1)).is_err());
    assert!(reader.seek(SeekFrom::Start(u64::MAX)).is_err());
    assert!(reader.seek(SeekFrom::End(-2353)).is_err());
    reader.seek(SeekFrom::Start(0)).unwrap();
    assert!(matches!(reader.decode(2351), Err(Error::Limit { .. })));
}

#[test]
fn cue_supports_multiple_files_and_does_not_materialize_pregaps() {
    let sheet = CueSheet::parse("FILE \"sub\\data.bin\" BINARY\nTRACK 1 MODE2/2352\nINDEX 1 00:00:00\nTRACK 2 AUDIO\nINDEX 1 00:00:01\nFILE \"audio.bin\" BINARY\nTRACK 3 AUDIO\nPREGAP 00:02:00\nINDEX 1 00:00:00\n").unwrap();
    assert_eq!(
        sheet.files[0],
        std::path::PathBuf::from("sub").join("data.bin")
    );
    assert_eq!(sheet.track(3).unwrap().pregap_sectors, 150);
    assert_eq!(sheet.track_range(2, 4704).unwrap(), (2352, 2352));
    let pcm = RawTrackReader::new(Cursor::new(vec![0; 2352]), &sheet, 3)
        .unwrap()
        .decode(MAX_PCM_BYTES)
        .unwrap();
    assert_eq!(pcm.data.len(), 2352);
}

#[test]
fn cue_rejects_bad_times_modes_indices_and_paths() {
    for text in [
        "TRACK 2 AUDIO\nINDEX 1 00:00:00",
        "FILE d.bin BINARY\nTRACK 2 AUDIO",
        "FILE d.bin BINARY\nTRACK 2 AUDIO\nINDEX 1 00:60:00",
        "FILE d.bin BINARY\nTRACK 2 AUDIO\nINDEX 1 00:00:75",
        "FILE d.bin BINARY\nTRACK 2 AUDIO\nINDEX 1 00:00:00\nINDEX 1 00:00:01",
        "FILE d.bin BINARY\nTRACK 2 AUDIO\nINDEX 1 00:00:02\nTRACK 3 AUDIO\nINDEX 1 00:00:01",
        "FILE d.bin BINARY\nTRACK 2 AUDIO\nINDEX 1 00:00:00\nINDEX 2 00:00:05\nTRACK 3 AUDIO\nINDEX 0 00:00:03\nINDEX 1 00:00:06",
        "FILE d.bin BINARY\nTRACK 0 AUDIO\nINDEX 1 00:00:00",
        "FILE d.bin BINARY\nTRACK 1 MODE1/2048\nINDEX 1 00:00:00\nTRACK 2 AUDIO\nINDEX 1 00:00:01",
        "FILE d.bin BINARY\nTRACK 2 AUDIO\nPOSTGAP 00:02:00\nINDEX 1 00:00:00",
        "FILE d.bin MOTOROLA\nTRACK 2 AUDIO\nINDEX 1 00:00:00",
    ] {
        assert!(CueSheet::parse(text).is_err(), "{text}");
    }
    for path in [
        "../disc.bin",
        "sub/../../disc.bin",
        "C:/disc.bin",
        "/disc.bin",
        "\\\\host\\disc.bin",
        "sub//disc.bin",
        "",
    ] {
        assert!(
            CueSheet::parse(&format!(
                "FILE \"{path}\" BINARY\nTRACK 2 AUDIO\nINDEX 1 00:00:00"
            ))
            .is_err(),
            "{path}"
        );
    }
}

#[test]
fn cue_checks_real_file_length_and_text_limits() {
    assert!(matches!(
        cue().track_range(2, 2353),
        Err(Error::Malformed(_))
    ));
    assert!(matches!(
        cue().track_range(2, 4704),
        Err(Error::Truncated { .. })
    ));
    let prefix = "FILE disc.bin BINARY\nTRACK 2 AUDIO\nINDEX 1 00:00:00\nREM ";
    let at_limit = format!("{prefix}{}", "x".repeat(MAX_CUE_BYTES - prefix.len()));
    assert!(CueSheet::parse(&at_limit).is_ok());
    assert!(matches!(
        CueSheet::parse(&(at_limit + "x")),
        Err(Error::Limit { .. })
    ));
}

#[test]
fn stereo_interleaves_bytes_and_pads_the_shorter_side_with_unsigned_silence() {
    let left = Pcm {
        sample_rate: 22_050,
        channels: 1,
        bits_per_sample: 8,
        data: vec![0x12, 0xff],
    };
    let right = Pcm {
        data: vec![0x34],
        ..left.clone()
    };
    let stereo = audio::stereo(&left, &right).unwrap();
    assert_eq!(stereo.data, [0x12, 0x34, 0xff, 0x80]);
    assert_eq!(
        (
            stereo.channels,
            stereo.bits_per_sample,
            stereo.frame_count()
        ),
        (2, 8, 2)
    );
    assert_eq!(
        audio::stereo(&right, &left).unwrap().data,
        [0x34, 0x12, 0x80, 0xff]
    );
    for bad in [
        Pcm {
            sample_rate: 44_100,
            ..right.clone()
        },
        Pcm {
            channels: 2,
            ..right.clone()
        },
        Pcm {
            bits_per_sample: 16,
            ..right
        },
    ] {
        assert!(matches!(
            audio::stereo(&left, &bad),
            Err(Error::Unsupported(_))
        ));
    }
}

#[test]
fn zero_channels_and_zero_sample_rate_are_rejected_with_consistent_dependent_fields() {
    let mut bytes = wave(1, 8, &[128]);
    bytes[22..24].copy_from_slice(&0_u16.to_le_bytes());
    bytes[28..32].copy_from_slice(&0_u32.to_le_bytes());
    bytes[32..34].copy_from_slice(&0_u16.to_le_bytes());
    assert!(matches!(wav::decode(&bytes), Err(Error::Malformed(_))));
    let mut bytes = wave(1, 8, &[128]);
    bytes[24..28].copy_from_slice(&0_u32.to_le_bytes());
    bytes[28..32].copy_from_slice(&0_u32.to_le_bytes());
    assert!(matches!(wav::decode(&bytes), Err(Error::Malformed(_))));
}

#[test]
fn copy_control_flags_do_not_change_a_binary_track_extent() {
    let text = "FILE disc.bin BINARY\nTRACK 1 MODE1/2352\nINDEX 1 00:00:00\nTRACK 2 AUDIO\nFLAGS DCP\nINDEX 1 00:00:01\n";
    assert_eq!(
        CueSheet::parse(text).unwrap().track_range(2, 4704).unwrap(),
        (2352, 2352)
    );
    assert_eq!(
        CueSheet::parse(&text.replace("FLAGS DCP", "FLAGS SCMS"))
            .unwrap()
            .track_range(2, 4704)
            .unwrap(),
        (2352, 2352)
    );
    assert!(CueSheet::parse(&text.replace("FLAGS DCP", "FLAGS")).is_err());
    assert!(CueSheet::parse(&text.replace("FLAGS DCP", "FLAGS XYZ")).is_err());
}

#[test]
fn cue_accepts_standard_directives_from_common_rippers() {
    let text = "CDTEXTFILE \"disc.cdt\"\nFILE \"data.iso\" BINARY\nTRACK 1 MODE1/2048\nINDEX 1 00:00:00\nFILE \"audio.bin\" BINARY\nTRACK 2 AUDIO\nFLAGS DCP PRE 4CH\nINDEX 1 00:00:00\nPOSTGAP 00:02:00\nTRACK 3 AUDIO\nINDEX 1 00:00:01\n";
    let sheet = CueSheet::parse(text).unwrap();
    assert_eq!(
        sheet.track(1).unwrap().mode,
        system35_core::audio::cue::TrackMode::Mode1Cooked
    );
    // A postgap is absent from the file and does not move the next track.
    assert_eq!(sheet.track_range(2, 4704).unwrap(), (0, 2352));
    assert_eq!(sheet.track_range(3, 4704).unwrap(), (2352, 2352));
}
