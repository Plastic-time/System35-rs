use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};
use system35_core::ald::Archive;
use system35_core::audio::wav;

#[path = "../../system35-core/tests/support/mod.rs"]
mod support;

#[path = "../../system35-host/tests/fixtures/music.rs"]
#[allow(dead_code)]
mod music_fixtures;

#[path = "../../system35-core/tests/support/iso.rs"]
mod iso_fixture;

struct Fixture(PathBuf);
impl Fixture {
    fn new(body: &[u8]) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let directory = std::env::temp_dir().join(format!(
            "system35-audio-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&directory).unwrap();
        let mut page = b"S350".to_vec();
        page.extend(32u32.to_le_bytes());
        page.extend((32 + body.len() as u32).to_le_bytes());
        page.extend(0u32.to_le_bytes());
        page.resize(32, 0);
        page.extend(body);
        fs::write(
            directory.join("syntheticSA.ALD"),
            support::fixture(1, &[(b"synthetic.SCO", &page)], &[(1, 1)], true),
        )
        .unwrap();
        fs::write(
            directory.join("syntheticWA.ALD"),
            support::fixture(1, &[(b"effect.WAV", &wave())], &[(1, 1)], true),
        )
        .unwrap();
        Self(directory)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
        assert!(
            self.0
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("system35-audio-")
        );
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn wave() -> Vec<u8> {
    let mut wave = b"RIFF".to_vec();
    wave.extend(40u32.to_le_bytes());
    wave.extend(b"WAVEfmt ");
    wave.extend(16u32.to_le_bytes());
    wave.extend(1u16.to_le_bytes());
    wave.extend(1u16.to_le_bytes());
    wave.extend(22050u32.to_le_bytes());
    wave.extend(22050u32.to_le_bytes());
    wave.extend(1u16.to_le_bytes());
    wave.extend(8u16.to_le_bytes());
    wave.extend(b"data");
    wave.extend(4u32.to_le_bytes());
    wave.extend([0, 128, 255, 64]);
    wave
}

fn run(path: &Path, args: &[&str]) -> Output {
    // Large traces use a file to avoid anonymous-pipe backpressure on Windows.
    let stderr = path.join("trace.stderr");
    let mut output = Command::new(
        std::env::var_os("SYSTEM35_RUN_TEST_EXE")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_system35").into()),
    )
    .arg("run")
    .arg(path)
    .args(args)
    .stderr(File::create(&stderr).unwrap())
    .output()
    .unwrap();
    output.stderr = fs::read(&stderr).unwrap();
    fs::remove_file(stderr).unwrap();
    output
}

#[test]
fn simple_sound_commands_emit_audio_events() {
    let fixture = Fixture::new(b"SP\x41\x7f\x41\x7fSS\x42\x7fSS\x40\x7fZZ\0");
    let output = run(&fixture.0, &["--trace"]);
    assert!(output.status.success(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.lines().any(|line| line.starts_with("audio\t")
            && line.contains("\tSP\taction=play\tsource=effect:1")),
        "{stderr}"
    );
}

#[test]
fn a_data_only_cue_keeps_effects_and_an_explicit_music_override_reports_its_error() {
    let fixture = Fixture::new(b"SS\x41\x7fSP\x41\x7f\x40\x7fZZ\0");
    let scenario = fs::read(fixture.0.join("syntheticSA.ALD")).unwrap();
    let effects = fs::read(fixture.0.join("syntheticWA.ALD")).unwrap();
    let disc = fixture.0.join("disc");
    fs::create_dir(&disc).unwrap();
    let image = iso_fixture::image(
        &[
            (b"syntheticSA.ALD;1", &scenario),
            (b"syntheticWA.ALD;1", &effects),
        ],
        false,
    );
    fs::write(disc.join("DISC.img"), image).unwrap();
    let cue = disc.join("DISC.cue");
    fs::write(
        &cue,
        "FILE DISC.img BINARY\nTRACK 1 MODE1/2048\nINDEX 1 00:00:00\n",
    )
    .unwrap();
    let output = run(&disc, &["--trace"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("notice: no music found"), "{stderr}");
    assert!(
        stderr.lines().any(|line| line.starts_with("audio\t")
            && line.contains("\tSP\taction=play\tsource=effect:1")),
        "{stderr}"
    );
    let explicit = run(&disc, &["--music", cue.to_str().unwrap()]);
    assert!(!explicit.status.success());
    assert!(String::from_utf8_lossy(&explicit.stderr).contains("cue has no playable music tracks"));
}

#[test]
fn run_reports_audio_commands_and_sources_without_opening_a_device() {
    let fixture = Fixture::new(b"MV\0\x64\x7fSP\x41\x7f\x40\x7fSM\x41\x7fSQ\x41\x7f\x41\x7f\x41\x7fSS\x42\x7fSS\x40\x7fZZ\0");
    let output = run(&fixture.0, &["--trace"]);
    assert!(output.status.success(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    let lines: Vec<_> = stderr
        .lines()
        .filter(|line| line.starts_with("audio\t"))
        .collect();
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.contains("\tSP\taction=play"))
            .count(),
        1,
        "{stderr}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.contains("source=effect:1\tloop=0") && line.ends_with("available=1")),
        "{stderr}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.contains("action=preload\tsource=effect:1")),
        "{stderr}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.contains("source=stereo:1,1") && line.ends_with("available=1")),
        "{stderr}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.contains("source=cd:3") && line.ends_with("available=0")),
        "{stderr}"
    );
    assert!(
        lines.iter().any(|line| line.contains("\tSS\taction=stop")),
        "{stderr}"
    );
    assert_eq!(
        stderr.matches("notice: no music found;").count(),
        1,
        "{stderr}"
    );
    assert!(output.stdout.is_empty());
    assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 2);
}

#[test]
fn numbered_music_is_discovered_without_flags_and_can_be_overridden() {
    let fixture = Fixture::new(b"SS\x41\x7fZZ\0");
    let music = fixture.0.join("bgm");
    fs::create_dir(&music).unwrap();
    fs::write(music.join("Track02.wav"), wave()).unwrap();
    for args in [
        vec!["--trace"],
        vec!["--trace", "--music", music.to_str().unwrap()],
    ] {
        let output = run(&fixture.0, &args);
        assert!(output.status.success(), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr
                .lines()
                .any(|line| line.contains("source=cd:2") && line.ends_with("available=1")),
            "{stderr}"
        );
        assert!(!stderr.contains("no music found"), "{stderr}");
    }
}

#[test]
fn an_unusable_music_file_is_silent_and_the_game_continues() {
    let fixture = Fixture::new(b"SS\x41\x7fSS\x40\x7fSS\x41\x7fZZ\0");
    let music = fixture.0.join("bgm");
    fs::create_dir(&music).unwrap();
    // Leading padding hides the first MPEG frame from the format probe.
    let mut mp3 = vec![0; 512];
    mp3.extend_from_slice(music_fixtures::MP3);
    fs::write(music.join("Track02.mp3"), mp3).unwrap();
    let output = run(&fixture.0, &["--trace"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert_eq!(
        stderr.matches("notice: music track 2 is unusable").count(),
        1,
        "{stderr}"
    );
    assert!(
        stderr
            .lines()
            .any(|line| line.contains("source=cd:2") && line.ends_with("available=0")),
        "{stderr}"
    );
}

#[test]
fn an_empty_effect_is_reported_by_the_host_rather_than_the_vm() {
    let fixture = Fixture::new(b"SP\x41\x7f\x41\x7fZZ\0");
    let mut empty = wave();
    empty.truncate(44);
    empty[4..8].copy_from_slice(&36_u32.to_le_bytes());
    empty[40..44].copy_from_slice(&0_u32.to_le_bytes());
    fs::write(
        fixture.0.join("syntheticWA.ALD"),
        support::fixture(1, &[(b"empty.WAV", &empty)], &[(1, 1)], true),
    )
    .unwrap();
    let output = run(&fixture.0, &[]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("source has no audio frames"), "{stderr}");
    assert!(
        stderr.contains("host unavailable: audio source"),
        "{stderr}"
    );
}

#[test]
fn malformed_effect_fails_with_the_audio_diagnostic_and_vm_location() {
    let fixture = Fixture::new(b"SP\x41\x7f\x41\x7fZZ\0");
    fs::write(
        fixture.0.join("syntheticWA.ALD"),
        support::fixture(1, &[(b"bad.WAV", b"RIFF")], &[(1, 1)], true),
    )
    .unwrap();
    let output = run(&fixture.0, &[]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("truncated audio"), "{stderr}");
    assert!(
        stderr.contains("VM page 0 at 0x00000020: host unavailable: audio source"),
        "{stderr}"
    );
}

#[test]
fn both_japanese_sets_decode_all_effects_with_an_exact_pcm_fingerprint() {
    let Some(root) = std::env::var_os("SYSTEM35_SAMPLES") else {
        eprintln!("SKIP audio corpus: SYSTEM35_SAMPLES is unset");
        return;
    };
    let mut queue = vec![PathBuf::from(root)];
    let mut registered = None;
    let mut scenarios = [false; 2];
    while let Some(directory) = queue.pop() {
        for entry in fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                queue.push(entry.path());
                continue;
            }
            let path = entry.path();
            if !path
                .extension()
                .is_some_and(|value| value.eq_ignore_ascii_case("ald"))
            {
                continue;
            }
            let size = entry.metadata().unwrap().len();
            if ![2_150_928, 3_274_000].contains(&size) {
                continue;
            }
            let hash = format!("{:x}", Sha256::digest(fs::read(&path).unwrap()));
            match hash.as_str() {
                "159612c81aa858fcd54a20215e6771bc55901b7c298a4302b4fd65398b810ce1" => {
                    registered = Some(path)
                }
                "2fda9060fa41095086025009357c0df0c47674a5af8557acdc5ccfc88a059328" => {
                    scenarios[0] = true
                }
                "6803ff7b17b1a06850f33f8ee5eff7b3b6f774fcd18293b6f3308addc4a668b7" => {
                    scenarios[1] = true
                }
                _ => {}
            }
        }
    }
    assert_eq!(
        scenarios,
        [true, true],
        "both Japanese scenario sets are required"
    );
    let path = registered.expect("registered shared WA archive is required");
    for set in ["JP-CD", "JP-update"] {
        let mut archive = Archive::open(File::open(&path).unwrap(), 1).unwrap();
        let mut hash = Sha256::new();
        let (mut count, mut total, mut eight, mut sixteen) = (0, 0, 0, 0);
        let mut failed = Vec::new();
        let entries = archive.entries().len();
        for index in 0..entries {
            let id = archive.entry(index).unwrap().link.index as u32 + 1;
            let mut bytes = Vec::new();
            archive.write_entry(index, &mut bytes).unwrap();
            let pcm = match wav::decode(&bytes) {
                Ok(pcm) => pcm,
                Err(error) => {
                    failed.push((id, error.to_string()));
                    continue;
                }
            };
            assert_eq!((pcm.channels, pcm.sample_rate), (1, 22050));
            match pcm.bits_per_sample {
                8 => eight += 1,
                16 => sixteen += 1,
                _ => panic!("unexpected PCM width"),
            }
            hash.update(id.to_le_bytes());
            hash.update(&pcm.data);
            total += pcm.data.len();
            count += 1;
        }
        eprintln!(
            "{set}: decoded={count}, failed={}, PCM bytes={total}",
            failed.len()
        );
        assert!(failed.is_empty(), "{failed:?}");
        assert_eq!((count, total, eight, sixteen), (51, 2_139_018, 48, 3));
        assert_eq!(
            format!("{:x}", hash.finalize()),
            "c04d824ebba0faf9269874996d21bc173a40359267f5d73c5a5219e258d443e8"
        );
    }
}

#[test]
fn both_japanese_sets_pin_the_audio_trace_through_the_first_turn() {
    let Some(root) = std::env::var_os("SYSTEM35_SAMPLES") else {
        eprintln!("SKIP audio trace corpus: SYSTEM35_SAMPLES is unset");
        return;
    };
    let mut queue = vec![PathBuf::from(root)];
    let mut effects = None;
    let mut scenarios = [None, None];
    let mut cue = None;
    while let Some(directory) = queue.pop() {
        for entry in fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                queue.push(entry.path());
                continue;
            }
            let path = entry.path();
            let audio_index = path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("ald"))
                && [2_150_928, 3_274_000].contains(&entry.metadata().unwrap().len());
            let cue_index = path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("cue"))
                && entry.metadata().unwrap().len() < 64 * 1024;
            if !audio_index && !cue_index {
                continue;
            }
            let hash = format!("{:x}", Sha256::digest(fs::read(&path).unwrap()));
            match hash.as_str() {
                "159612c81aa858fcd54a20215e6771bc55901b7c298a4302b4fd65398b810ce1" => {
                    effects = Some(path)
                }
                "2fda9060fa41095086025009357c0df0c47674a5af8557acdc5ccfc88a059328" => {
                    scenarios[0] = Some(path)
                }
                "6803ff7b17b1a06850f33f8ee5eff7b3b6f774fcd18293b6f3308addc4a668b7" => {
                    scenarios[1] = Some(path)
                }
                "3765dbc7fc0b26b0b0bdf58e4e173d4deda91c8b7050d12b827dc767317fac06" => {
                    cue = Some(path)
                }
                _ => {}
            }
        }
    }
    let effects = effects.expect("shared Japanese effect archive is required");
    let cue = cue.expect("registered Japanese cue sheet is required");
    let input = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kichikuou-input.txt");
    for (index, scenario) in scenarios.into_iter().enumerate() {
        let scenario = scenario.expect("both Japanese scenario sets are required");
        let fixture = Fixture::new(b"ZZ\0");
        fs::copy(scenario, fixture.0.join("syntheticSA.ALD")).unwrap();
        fs::copy(&effects, fixture.0.join("syntheticWA.ALD")).unwrap();
        let (seed, clock) = if index == 0 {
            ("42869281", "42869265")
        } else {
            ("43121843", "43121828")
        };
        let output = run(
            &fixture.0,
            &[
                "--trace",
                "--choices",
                "5",
                "--input",
                input.to_str().unwrap(),
                "--music",
                cue.to_str().unwrap(),
                "--seed",
                seed,
                "--clock-baseline",
                clock,
            ],
        );
        assert_eq!(
            output.status.code(),
            Some(3),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        let trace: String = stderr
            .lines()
            .filter(|line| line.starts_with("audio\t"))
            .map(|line| format!("{line}\n"))
            .collect();
        assert_eq!(trace.lines().count(), 32);
        let commands: Vec<_> = trace
            .lines()
            .filter(|line| !line.contains("\taction=repeat\t") && !line.contains("\taction=end\t"))
            .collect();
        assert_eq!(commands.len(), 18);
        // Effect End is timestamped when its queued DONE is dispatched. It can
        // precede a later handler even when the physical buffer returned earlier.
        assert_eq!(
            format!("{:x}", Sha256::digest(trace.as_bytes())),
            "820d0535c074884dfcaf8ff37393c027e41463dd59f33c1562b6d4fb5d159238"
        );
        eprintln!(
            "Japanese audio trace set {index}: 18 commands, 32 events, first-turn checkpoint reached"
        );
    }
}
