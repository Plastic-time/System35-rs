use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use system35_core::audio;
use system35_host::music::{Error, Limits, MusicLibrary};

#[path = "fixtures/music.rs"]
mod fixtures;

static NEXT: AtomicU64 = AtomicU64::new(0);
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "system35-music-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn directory(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(&path).unwrap();
        path.canonicalize().unwrap()
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        // Only this test's direct child of the system temporary directory.
        assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
        assert!(
            self.0
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("system35-music-")
        );
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn wav() -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&40_u32.to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16_u32.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&8000_u32.to_le_bytes());
    bytes.extend_from_slice(&8000_u32.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&8_u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&4_u32.to_le_bytes());
    bytes.extend_from_slice(&[0, 127, 128, 255]);
    bytes
}

fn disc(directory: &Path, name: &str) -> PathBuf {
    let path = directory.join(format!("{name}.cue"));
    fs::write(&path, format!("FILE \"{name}.bin\" BINARY\nTRACK 1 MODE1/2352\nINDEX 1 00:00:00\nTRACK 2 AUDIO\nINDEX 1 00:00:01\nTRACK 3 AUDIO\nINDEX 1 00:00:02\n")).unwrap();
    let mut bytes = vec![0xaa; 2352];
    bytes.extend_from_slice(&vec![0x11; 2352]);
    bytes.extend_from_slice(&vec![0x22; 2352]);
    fs::write(directory.join(format!("{name}.bin")), bytes).unwrap();
    path
}

#[test]
fn automatic_search_finds_the_disc_beside_an_extracted_game() {
    let temp = Temp::new();
    let game = temp.directory("release/extracted/GAMEDATA");
    let image = temp.directory("release/archive/Example");
    let cue = disc(&image, "DISC");
    let discovery = MusicLibrary::discover(&game, None).unwrap();
    let library = discovery.library.unwrap();
    assert_eq!(library.path(), cue);
    assert_eq!(library.tracks(), [2, 3]);
    assert_eq!(library.track_metadata(2).unwrap().frame_count, 588);
    assert_eq!(library.track_metadata(3).unwrap().duration_ms(), 13);
    assert_eq!(library.decode_track(2).unwrap().data, vec![0x11; 2352]);
    assert_eq!(library.decode_track(3).unwrap().data, vec![0x22; 2352]);
    assert!(matches!(
        library.decode_track(1),
        Err(Error::Audio(audio::Error::DataTrack(1)))
    ));
    assert!(matches!(
        library.decode_track(4),
        Err(Error::Audio(audio::Error::MissingTrack(4)))
    ));
    assert!(discovery.notices.is_empty(), "{:?}", discovery.notices);
    assert_eq!(discovery.searched[0], game.canonicalize().unwrap());
}

#[test]
fn a_valid_disc_takes_priority_over_conflicting_ripped_track_files() {
    let temp = Temp::new();
    let game = temp.directory("example/game");
    let cue = disc(&game, "DISC");
    let bgm = temp.directory("example/game/bgm");
    fs::write(bgm.join("Track02.wav"), wav()).unwrap();
    fs::write(bgm.join("Track02.mp3"), fixtures::MP3).unwrap();
    let library = MusicLibrary::discover(&game, None)
        .unwrap()
        .library
        .unwrap();
    assert_eq!(library.path(), cue);
}

#[test]
fn ripped_track_names_use_only_the_final_decimal_run_without_adding_one() {
    let temp = Temp::new();
    let bgm = temp.directory("bgm");
    for name in [
        "kichiku_02.wav",
        "Track03.WAV",
        "曲004.wav",
        "Track01.wav",
        "Track00.wav",
        "Track100.wav",
        "Track05-copy.wav",
        "Track06x.wav",
        "07 - Opening.wav",
        "kichiku_08_v2.wav",
        "theme_v9.wav",
        "2024 best.wav",
    ] {
        fs::write(bgm.join(name), wav()).unwrap();
    }
    let library = MusicLibrary::discover(&bgm, Some(&bgm))
        .unwrap()
        .library
        .unwrap();
    assert_eq!(library.tracks(), [2, 3, 4, 7, 8]);
    assert_eq!(library.decode_track(2).unwrap().data, [0, 127, 128, 255]);
    assert!(library.track_metadata(5).is_err());
    // Metadata is cached: later SS calls do not scan or decode the source.
    library.track_metadata(2).unwrap();
    fs::remove_file(bgm.join("kichiku_02.wav")).unwrap();
    assert_eq!(library.track_metadata(2).unwrap().frame_count, 4);
}

#[test]
fn cue_sources_take_priority_over_numbered_rips() {
    let temp = Temp::new();
    let game = temp.directory("release/game");
    let bgm = temp.directory("release/bgm");
    fs::write(bgm.join("Track02.wav"), wav()).unwrap();
    disc(&game, "DISC");
    let library = MusicLibrary::discover(&game, None)
        .unwrap()
        .library
        .unwrap();
    assert_eq!(library.path(), game.join("DISC.cue"));
}

#[test]
fn several_sources_use_the_nearest_and_report_the_others() {
    let temp = Temp::new();
    let first = temp.directory("first");
    let second = temp.directory("second");
    let cue1 = disc(&first, "DISC");
    let cue2 = disc(&second, "DISC");
    let discovery = MusicLibrary::discover(&temp.0, Some(&temp.0)).unwrap();
    assert_eq!(
        discovery.library.unwrap().path(),
        cue1.canonicalize().unwrap()
    );
    assert_eq!(discovery.notices.len(), 1, "{:?}", discovery.notices);
    assert!(discovery.notices[0].contains("several music sources"));
    // The game's own folder is nearer than a sibling, whatever the names.
    let discovery = MusicLibrary::discover(&second, None).unwrap();
    assert_eq!(
        discovery.library.unwrap().path(),
        cue2.canonicalize().unwrap()
    );
    assert_eq!(
        MusicLibrary::discover(&temp.0, Some(&cue2))
            .unwrap()
            .library
            .unwrap()
            .path(),
        cue2.canonicalize().unwrap()
    );
}

#[test]
fn one_track_in_several_formats_uses_the_lossless_file() {
    let temp = Temp::new();
    let bgm = temp.directory("bgm");
    // Another edition ships every track as both MP3 and WAV.
    fs::write(bgm.join("kichiku_02.mp3"), fixtures::MP3).unwrap();
    fs::write(bgm.join("kichiku_02.wav"), wav()).unwrap();
    fs::write(bgm.join("kichiku_03.mp3"), fixtures::MP3).unwrap();
    let discovery = MusicLibrary::discover(&bgm, Some(&bgm)).unwrap();
    assert!(discovery.notices.is_empty(), "{:?}", discovery.notices);
    let library = discovery.library.unwrap();
    assert_eq!(library.tracks(), [2, 3]);
    assert_eq!(library.decode_track(2).unwrap().data, [0, 127, 128, 255]);
    // Two files of one format are reported; the first in name order is used.
    fs::write(bgm.join("other_2.wav"), wav()).unwrap();
    let discovery = MusicLibrary::discover(&bgm, Some(&bgm)).unwrap();
    assert_eq!(discovery.notices.len(), 1, "{:?}", discovery.notices);
    assert!(discovery.notices[0].contains("kichiku_02.wav"));
    assert_eq!(discovery.library.unwrap().tracks(), [2, 3]);
}

#[test]
fn multiple_ripped_directories_are_not_merged_into_a_disc() {
    let temp = Temp::new();
    for (directory, track) in [("one", 2), ("two", 3)] {
        let path = temp.directory(directory);
        fs::write(path.join(format!("Track0{track}.wav")), wav()).unwrap();
    }
    let discovery = MusicLibrary::discover(&temp.0, Some(&temp.0)).unwrap();
    assert_eq!(discovery.library.unwrap().tracks(), [2]);
    assert_eq!(discovery.notices.len(), 1, "{:?}", discovery.notices);
}

#[test]
fn unreadable_cues_are_reported_and_skipped() {
    let temp = Temp::new();
    let game = temp.directory("game");
    // A Shift-JIS title with an ASCII image name is still a usable sheet.
    let mut sheet = b"TITLE \"\x8b\x53\x92\x7b\"\r\n".to_vec();
    sheet.extend(b"FILE \"DISC.bin\" BINARY\r\nTRACK 1 MODE1/2352\r\nINDEX 1 00:00:00\r\nTRACK 2 AUDIO\r\nINDEX 1 00:00:01\r\n");
    fs::write(game.join("DISC.bin"), vec![0; 2 * 2352]).unwrap();
    fs::write(game.join("DISC.cue"), &sheet).unwrap();
    let other = temp.directory("other");
    fs::write(
        other.join("broken.cue"),
        "FILE x.bin BINARY\nTRACK 2 AUDIO\n",
    )
    .unwrap();
    fs::write(other.join("x.bin"), vec![0; 2352]).unwrap();
    let discovery = MusicLibrary::discover(&game, None).unwrap();
    assert_eq!(discovery.library.unwrap().tracks(), [2]);
    assert!(
        discovery
            .notices
            .iter()
            .any(|notice| notice.contains("broken.cue")),
        "{:?}",
        discovery.notices
    );
    // A non-UTF-8 image name cannot be resolved and is not guessed.
    let sheet = b"FILE \"\x8b\x53.bin\" BINARY\r\nTRACK 2 AUDIO\r\nINDEX 1 00:00:00\r\n";
    fs::write(game.join("DISC.cue"), sheet).unwrap();
    let discovery = MusicLibrary::discover(&game, Some(&game)).unwrap();
    assert!(discovery.library.is_none());
}

#[test]
fn absent_music_returns_a_stable_list_of_searched_directories() {
    let temp = Temp::new();
    let game = temp.directory("release/game");
    temp.directory("release/z");
    temp.directory("release/a");
    let first = MusicLibrary::discover(&game, None).unwrap();
    let second = MusicLibrary::discover(&game, None).unwrap();
    assert!(first.library.is_none());
    assert_eq!(first.searched, second.searched);
    let root = game.parent().unwrap();
    assert_eq!(
        first.searched[..4],
        [
            game.clone(),
            root.to_owned(),
            root.join("a"),
            root.join("z")
        ]
    );
}

#[test]
fn discovery_has_a_depth_and_directory_budget() {
    let temp = Temp::new();
    let root = temp.directory("release");
    let deep = temp.directory("release/a/b/c");
    disc(&deep, "hidden");
    assert!(
        MusicLibrary::discover(&root, Some(&root))
            .unwrap()
            .library
            .is_none()
    );
    fs::write(root.join("Track02.wav"), wav()).unwrap();
    for index in 0..129 {
        fs::create_dir(root.join(format!("dir-{index:03}"))).unwrap();
    }
    // The budget stops the search but keeps what was already found.
    let discovery = MusicLibrary::discover(&root, Some(&root)).unwrap();
    assert_eq!(discovery.searched.len(), 128);
    assert_eq!(discovery.library.unwrap().tracks(), [2]);
    assert!(discovery.notices[0].contains("stopped after 128"));
}

#[test]
fn a_cue_with_a_missing_image_is_not_an_available_source() {
    let temp = Temp::new();
    fs::write(
        temp.0.join("missing.cue"),
        "FILE missing.bin BINARY\nTRACK 2 AUDIO\nINDEX 1 00:00:00\n",
    )
    .unwrap();
    assert!(
        MusicLibrary::discover(&temp.0, Some(&temp.0))
            .unwrap()
            .library
            .is_none()
    );
    assert!(matches!(
        MusicLibrary::discover(&temp.0, Some(&temp.0.join("missing.cue"))),
        Err(Error::Io(_))
    ));
}

#[test]
fn cue_image_paths_cannot_escape_the_cue_directory() {
    let temp = Temp::new();
    let game = temp.directory("game");
    fs::write(
        game.join("DISC.cue"),
        "FILE ../outside.bin BINARY\nTRACK 2 AUDIO\nINDEX 1 00:00:00\n",
    )
    .unwrap();
    fs::write(temp.0.join("outside.bin"), vec![0; 2352]).unwrap();
    let discovery = MusicLibrary::discover(&game, Some(&game)).unwrap();
    assert!(discovery.library.is_none());
    assert_eq!(discovery.notices.len(), 1, "{:?}", discovery.notices);
    assert!(MusicLibrary::discover(&game, Some(&game.join("DISC.cue"))).is_err());
}

#[test]
fn compressed_fixtures_decode_silently_to_pcm_and_have_matching_metadata() {
    for (extension, bytes) in [
        ("flac", fixtures::FLAC),
        ("ogg", fixtures::OGG),
        ("mp3", fixtures::MP3),
    ] {
        let temp = Temp::new();
        fs::write(temp.0.join(format!("Track02.{extension}")), bytes).unwrap();
        let library = MusicLibrary::discover(&temp.0, Some(&temp.0))
            .unwrap()
            .library
            .unwrap();
        let metadata = library.track_metadata(2).unwrap();
        let pcm = library
            .decode_track(2)
            .unwrap_or_else(|error| panic!("{extension}: {error:?}"));
        assert_eq!(
            (pcm.sample_rate, pcm.channels, pcm.bits_per_sample),
            (8000, 1, 16),
            "{extension}"
        );
        assert_eq!(pcm.frame_count(), 800, "{extension}");
        assert_eq!(metadata, pcm.metadata(), "{extension}");
        assert!(pcm.data.iter().any(|byte| *byte != 0), "{extension}");
        if extension == "flac" {
            let original: Vec<u8> = [1000_i16, -2000, 3000, -4000]
                .repeat(200)
                .iter()
                .flat_map(|sample| sample.to_le_bytes())
                .collect();
            assert_eq!(pcm.data, original);
        }
    }
}

#[test]
fn compressed_source_and_output_limits_accept_exact_and_reject_plus_one() {
    for (extension, bytes) in [
        ("flac", fixtures::FLAC),
        ("ogg", fixtures::OGG),
        ("mp3", fixtures::MP3),
    ] {
        let temp = Temp::new();
        fs::write(temp.0.join(format!("Track02.{extension}")), bytes).unwrap();
        let library = MusicLibrary::discover(&temp.0, Some(&temp.0))
            .unwrap()
            .library
            .unwrap();
        let exact = Limits {
            source_bytes: bytes.len() as u64,
            pcm_bytes: 1600,
        };
        assert_eq!(
            library
                .decode_track_with_limits(2, exact)
                .unwrap_or_else(|error| panic!("{extension}: {error:?}"))
                .data
                .len(),
            1600,
            "{extension}"
        );
        assert!(
            matches!(
                library.decode_track_with_limits(
                    2,
                    Limits {
                        source_bytes: bytes.len() as u64 - 1,
                        ..exact
                    }
                ),
                Err(Error::Audio(audio::Error::Limit {
                    resource: "source bytes",
                    ..
                }))
            ),
            "{extension}"
        );
        assert!(
            matches!(
                library.decode_track_with_limits(
                    2,
                    Limits {
                        pcm_bytes: 1599,
                        ..exact
                    }
                ),
                Err(Error::Audio(audio::Error::Limit {
                    resource: "PCM bytes",
                    ..
                }))
            ),
            "{extension}"
        );
    }
}

#[test]
fn malformed_and_truncated_compressed_sources_return_errors() {
    for (extension, bytes) in [
        ("flac", fixtures::FLAC),
        ("ogg", fixtures::OGG),
        ("mp3", fixtures::MP3),
    ] {
        for length in [0, 1, 4, 32, bytes.len() / 2] {
            let temp = Temp::new();
            fs::write(
                temp.0.join(format!("Track02.{extension}")),
                &bytes[..length],
            )
            .unwrap();
            let library = MusicLibrary::discover(&temp.0, Some(&temp.0))
                .unwrap()
                .library
                .unwrap();
            assert!(
                library.decode_track(2).is_err(),
                "{extension} length={length}"
            );
        }
    }
}

#[test]
fn wav_and_raw_decoding_honor_smaller_output_limits() {
    let temp = Temp::new();
    fs::write(temp.0.join("Track02.wav"), wav()).unwrap();
    let library = MusicLibrary::discover(&temp.0, Some(&temp.0))
        .unwrap()
        .library
        .unwrap();
    assert!(matches!(
        library.decode_track_with_limits(
            2,
            Limits {
                pcm_bytes: 3,
                ..Limits::default()
            }
        ),
        Err(Error::Audio(audio::Error::Limit { .. }))
    ));
    let cue = disc(&temp.0, "DISC");
    let library = MusicLibrary::discover(&temp.0, Some(&cue))
        .unwrap()
        .library
        .unwrap();
    assert!(matches!(
        library.decode_track_with_limits(
            2,
            Limits {
                pcm_bytes: 2351,
                ..Limits::default()
            }
        ),
        Err(Error::Audio(audio::Error::Limit { .. }))
    ));
}

#[test]
fn vbr_without_xing_counts_real_packets_instead_of_the_probe_estimate() {
    let temp = Temp::new();
    let mut encoded = fixtures::MP3_LOW_FRAME.repeat(20);
    encoded.extend(fixtures::MP3_HIGH_FRAME.repeat(5));
    fs::write(temp.0.join("Track02.mp3"), encoded).unwrap();
    let library = MusicLibrary::discover(&temp.0, Some(&temp.0))
        .unwrap()
        .library
        .unwrap();
    let expected_frames = 25 * 576;
    assert_eq!(
        library.track_metadata(2).unwrap().frame_count,
        expected_frames
    );
    assert_eq!(
        library.decode_track(2).unwrap().frame_count(),
        expected_frames
    );
    // An estimate smaller than the true count must not trim later packets.
    let mut reverse = fixtures::MP3_HIGH_FRAME.repeat(20);
    reverse.extend(fixtures::MP3_LOW_FRAME.repeat(5));
    fs::write(temp.0.join("Track02.mp3"), reverse).unwrap();
    let library = MusicLibrary::discover(&temp.0, Some(&temp.0))
        .unwrap()
        .library
        .unwrap();
    assert_eq!(
        library.track_metadata(2).unwrap().frame_count,
        expected_frames
    );
    assert_eq!(
        library.decode_track(2).unwrap().frame_count(),
        expected_frames
    );
}

#[test]
fn wave_cue_is_skipped_during_automatic_rip_discovery_but_override_is_typed() {
    let temp = Temp::new();
    fs::write(temp.0.join("Track02.wav"), wav()).unwrap();
    let cue = temp.0.join("Album.cue");
    fs::write(
        &cue,
        "FILE \"Track02.wav\" WAVE\nTRACK 02 AUDIO\nINDEX 01 00:00:00\n",
    )
    .unwrap();
    let library = MusicLibrary::discover(&temp.0, Some(&temp.0))
        .unwrap()
        .library
        .unwrap();
    assert_eq!(library.decode_track(2).unwrap().data, [0, 127, 128, 255]);
    assert!(matches!(
        MusicLibrary::discover(&temp.0, Some(&cue)),
        Err(Error::Audio(audio::Error::Unsupported(_)))
    ));
}

fn flac_comment(comment: &[u8]) -> Vec<u8> {
    let mut audio_start = 4;
    loop {
        let header = &fixtures::FLAC[audio_start..audio_start + 4];
        let last = header[0] & 128 != 0;
        let size = u32::from_be_bytes([0, header[1], header[2], header[3]]) as usize;
        audio_start += 4 + size;
        if last {
            break;
        }
    }
    let mut bytes = fixtures::FLAC[..42].to_vec();
    bytes[4] &= 127;
    bytes.push(0x84);
    bytes.extend_from_slice(&(comment.len() as u32).to_be_bytes()[1..]);
    bytes.extend_from_slice(comment);
    bytes.extend_from_slice(&fixtures::FLAC[audio_start..]);
    bytes
}

#[test]
fn flac_comment_length_is_checked_before_allocation_and_valid_tags_still_decode() {
    let temp = Temp::new();
    let mut comment = 0_u32.to_le_bytes().to_vec();
    comment.extend_from_slice(&1_u32.to_le_bytes());
    comment.extend_from_slice(&(16_u32 * 1024 * 1024).to_le_bytes());
    let mut malformed = flac_comment(&comment);
    malformed.truncate(58);
    fs::write(temp.0.join("Track02.flac"), &malformed).unwrap();
    let library = MusicLibrary::discover(&temp.0, Some(&temp.0))
        .unwrap()
        .library
        .unwrap();
    let (result, largest) = allocation::measure(|| {
        library.decode_track_with_limits(
            2,
            Limits {
                source_bytes: 58,
                pcm_bytes: 1600,
            },
        )
    });
    assert!(result.is_err());
    assert!(
        largest <= 64 * 1024,
        "oversized metadata allocated {largest} bytes before rejecting a 58-byte source"
    );
    assert!(matches!(
        result,
        Err(Error::Audio(audio::Error::Truncated { .. }))
    ));
    let mut valid = 4_u32.to_le_bytes().to_vec();
    valid.extend_from_slice(b"test");
    valid.extend_from_slice(&1_u32.to_le_bytes());
    valid.extend_from_slice(&15_u32.to_le_bytes());
    valid.extend_from_slice(b"TITLE=Synthetic");
    fs::write(temp.0.join("Track02.flac"), flac_comment(&valid)).unwrap();
    assert_eq!(library.decode_track(2).unwrap().frame_count(), 800);
}

fn id3_title(declared: u32, payload: &[u8]) -> Vec<u8> {
    let size = 10 + payload.len() as u32;
    let mut bytes = b"ID3\x03\0\0".to_vec();
    bytes.extend_from_slice(&[
        (size >> 21) as u8 & 127,
        (size >> 14) as u8 & 127,
        (size >> 7) as u8 & 127,
        size as u8 & 127,
    ]);
    bytes.extend_from_slice(b"TIT2");
    bytes.extend_from_slice(&declared.to_be_bytes());
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(payload);
    bytes.extend_from_slice(fixtures::MP3);
    bytes
}

#[test]
fn id3_frame_length_is_checked_before_allocation_and_valid_tags_still_decode() {
    let temp = Temp::new();
    fs::write(temp.0.join("Track02.mp3"), id3_title(16 * 1024 * 1024, &[])).unwrap();
    let library = MusicLibrary::discover(&temp.0, Some(&temp.0))
        .unwrap()
        .library
        .unwrap();
    let (result, largest) = allocation::measure(|| library.decode_track(2));
    assert!(result.is_err());
    assert!(
        largest <= 64 * 1024,
        "oversized ID3 frame allocated {largest} bytes"
    );
    assert!(matches!(
        result,
        Err(Error::Audio(audio::Error::Truncated { .. }))
    ));
    fs::write(temp.0.join("Track02.mp3"), id3_title(10, b"\0Synthetic")).unwrap();
    assert_eq!(library.decode_track(2).unwrap().frame_count(), 800);
}

fn ogg_crc(page: &mut [u8]) {
    page[22..26].fill(0);
    let mut crc = 0_u32;
    for byte in &*page {
        crc ^= u32::from(*byte) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ 0x04c1_1db7
            } else {
                crc << 1
            };
        }
    }
    page[22..26].copy_from_slice(&crc.to_le_bytes());
}

#[test]
fn ogg_comment_lengths_are_validated_before_the_format_probe() {
    let temp = Temp::new();
    let mut bytes = fixtures::OGG.to_vec();
    let start = 58;
    let segments = usize::from(bytes[start + 26]);
    let body = start + 27 + segments;
    let end = body
        + bytes[start + 27..body]
            .iter()
            .map(|value| usize::from(*value))
            .sum::<usize>();
    let vendor_length = u32::from_le_bytes(bytes[body + 7..body + 11].try_into().unwrap()) as usize;
    let comment_length = body + 11 + vendor_length + 4;
    bytes[comment_length..comment_length + 4]
        .copy_from_slice(&(16_u32 * 1024 * 1024).to_le_bytes());
    ogg_crc(&mut bytes[start..end]);
    fs::write(temp.0.join("Track02.ogg"), bytes).unwrap();
    let library = MusicLibrary::discover(&temp.0, Some(&temp.0))
        .unwrap()
        .library
        .unwrap();
    let (result, largest) = allocation::measure(|| library.decode_track(2));
    assert!(result.is_err());
    assert!(
        largest <= 64 * 1024,
        "oversized Ogg comment allocated {largest} bytes"
    );
    assert!(matches!(
        result,
        Err(Error::Audio(audio::Error::Truncated { .. }))
    ));
}

#[test]
fn zero_xing_frame_count_returns_an_error_instead_of_panicking() {
    let temp = Temp::new();
    let mut bytes = fixtures::MP3.to_vec();
    bytes[41..45].fill(0);
    fs::write(temp.0.join("Track02.mp3"), bytes).unwrap();
    let library = MusicLibrary::discover(&temp.0, Some(&temp.0))
        .unwrap()
        .library
        .unwrap();
    assert!(library.decode_track(2).is_err());
}

#[allow(unsafe_code)]
mod allocation {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;
    thread_local! {
        static TRACK: Cell<bool> = const { Cell::new(false) };
        static LARGEST: Cell<usize> = const { Cell::new(0) };
    }
    struct Measured;
    fn observe(size: usize) {
        let _ = TRACK.try_with(|active| {
            if active.get() {
                let _ = LARGEST.try_with(|largest| largest.set(largest.get().max(size)));
            }
        });
    }
    // SAFETY: Calls are forwarded unchanged to System; the thread-local
    // counters only observe allocation sizes and never access allocations.
    unsafe impl GlobalAlloc for Measured {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            observe(layout.size());
            // SAFETY: Forward the caller's unchanged allocation layout.
            unsafe { System.alloc(layout) }
        }
        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            observe(layout.size());
            // SAFETY: Forward the caller's unchanged allocation layout.
            unsafe { System.alloc_zeroed(layout) }
        }
        unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            observe(size);
            // SAFETY: Forward the caller's live pointer, layout and new size.
            unsafe { System.realloc(pointer, layout, size) }
        }
        unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
            // SAFETY: Forward the original pointer and allocation layout.
            unsafe { System.dealloc(pointer, layout) }
        }
    }
    #[global_allocator]
    static ALLOCATOR: Measured = Measured;
    pub fn measure<T>(operation: impl FnOnce() -> T) -> (T, usize) {
        LARGEST.with(|largest| largest.set(0));
        TRACK.with(|active| active.set(true));
        let result = operation();
        TRACK.with(|active| active.set(false));
        (result, LARGEST.with(Cell::get))
    }
}

#[test]
fn a_separate_cooked_data_file_is_neither_required_nor_read() {
    let temp = Temp::new();
    let game = temp.directory("game");
    fs::write(
        game.join("DISC.cue"),
        "FILE \"DATA.ISO\" BINARY\nTRACK 1 MODE1/2048\nINDEX 1 00:00:00\nFILE \"AUDIO.BIN\" BINARY\nTRACK 2 AUDIO\nINDEX 1 00:00:00\n",
    )
    .unwrap();
    fs::write(game.join("AUDIO.BIN"), vec![0x33; 2352]).unwrap();
    let library = MusicLibrary::discover(&game, None)
        .unwrap()
        .library
        .unwrap();
    assert_eq!(library.decode_track(2).unwrap().data, vec![0x33; 2352]);
}
