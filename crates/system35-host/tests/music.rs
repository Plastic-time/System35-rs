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
fn automatic_search_finds_the_distribution_disc_without_crossing_its_boundary() {
    let temp = Temp::new();
    let game = temp.directory("free-distribution-20210123/data-track/GAMEDATA");
    let image = temp.directory("free-distribution-20210123/extracted-archive/Example");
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
    let root = game.parent().unwrap().parent().unwrap();
    assert!(discovery.searched.iter().all(|path| path.starts_with(root)));
    assert_eq!(discovery.searched[0], game.canonicalize().unwrap());
}

#[test]
fn a_valid_disc_takes_priority_over_conflicting_ripped_track_files() {
    let temp = Temp::new();
    let game = temp.directory("free-distribution-example/game");
    let cue = disc(&game, "DISC");
    let bgm = temp.directory("free-distribution-example/game/bgm");
    fs::write(bgm.join("Track02.wav"), wav()).unwrap();
    fs::write(bgm.join("Track02.mp3"), fixtures::MP3).unwrap();
    let library = MusicLibrary::discover(&game, None).unwrap().library.unwrap();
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
    ] {
        fs::write(bgm.join(name), wav()).unwrap();
    }
    let library = MusicLibrary::discover(&bgm, Some(&bgm))
        .unwrap()
        .library
        .unwrap();
    assert_eq!(library.tracks(), [2, 3, 4]);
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
    let game = temp.directory("free-distribution/game");
    let bgm = temp.directory("free-distribution/bgm");
    fs::write(bgm.join("Track02.wav"), wav()).unwrap();
    disc(&game, "DISC");
    let library = MusicLibrary::discover(&game, None)
        .unwrap()
        .library
        .unwrap();
    assert_eq!(library.path(), game.join("DISC.cue"));
}

#[test]
fn conflicting_cues_or_duplicate_physical_tracks_require_an_explicit_source() {
    let temp = Temp::new();
    let first = temp.directory("first");
    let second = temp.directory("second");
    let cue1 = disc(&first, "DISC");
    let cue2 = disc(&second, "DISC");
    assert!(
        matches!(MusicLibrary::discover(&temp.0, Some(&temp.0)), Err(Error::Ambiguous(paths)) if paths.len() == 2)
    );
    assert_eq!(
        MusicLibrary::discover(&temp.0, Some(&cue2))
            .unwrap()
            .library
            .unwrap()
            .path(),
        cue2.canonicalize().unwrap()
    );
    fs::remove_file(cue1).unwrap();
    fs::remove_file(cue2).unwrap();
    fs::write(first.join("Track02.wav"), wav()).unwrap();
    fs::write(first.join("other_2.mp3"), fixtures::MP3).unwrap();
    assert!(
        matches!(MusicLibrary::discover(&first, Some(&first)), Err(Error::Ambiguous(paths)) if paths.len() == 2)
    );
}

#[test]
fn multiple_ripped_directories_are_not_merged_into_a_disc() {
    let temp = Temp::new();
    for directory in ["one", "two"] {
        let path = temp.directory(directory);
        fs::write(path.join("Track02.wav"), wav()).unwrap();
    }
    assert!(
        matches!(MusicLibrary::discover(&temp.0, Some(&temp.0)), Err(Error::Ambiguous(paths)) if paths.len() == 2)
    );
}

#[test]
fn absent_music_returns_a_stable_list_of_searched_directories() {
    let temp = Temp::new();
    let game = temp.directory("free-distribution/game");
    temp.directory("free-distribution/z");
    temp.directory("free-distribution/a");
    let first = MusicLibrary::discover(&game, None).unwrap();
    let second = MusicLibrary::discover(&game, None).unwrap();
    assert!(first.library.is_none());
    assert_eq!(first.searched, second.searched);
    let root = game.parent().unwrap();
    assert_eq!(
        first.searched,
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
    let root = temp.directory("free-distribution");
    let deep = temp.directory("free-distribution/a/b/c");
    disc(&deep, "hidden");
    assert!(
        MusicLibrary::discover(&root, None)
            .unwrap()
            .library
            .is_none()
    );
    for index in 0..129 {
        fs::create_dir(root.join(format!("dir-{index:03}"))).unwrap();
    }
    assert!(matches!(
        MusicLibrary::discover(&root, None),
        Err(Error::SearchLimit(_))
    ));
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
    assert!(MusicLibrary::discover(&game, Some(&game)).is_err());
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
