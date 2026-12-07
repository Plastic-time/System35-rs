#![cfg(feature = "desktop")]

use std::path::Path;
use std::process::{Command, Output};

trait TestOutput {
    fn test_output(&mut self) -> std::io::Result<Output>;
}
impl TestOutput for Command {
    fn test_output(&mut self) -> std::io::Result<Output> {
        #[cfg(all(windows, feature = "testing"))]
        if std::env::var_os("SYSTEM35_TEST_DESKTOP").is_some() {
            use std::sync::{
                Arc,
                atomic::{AtomicBool, Ordering},
            };
            use std::time::{Duration, Instant};
            let mut child = self
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()?;
            let pid = child.id();
            let done = Arc::new(AtomicBool::new(false));
            let stop = done.clone();
            let helper = std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    system35_desktop::testing::answer_quit(pid).unwrap();
                    std::thread::sleep(Duration::from_millis(2));
                }
            });
            let until = Instant::now() + Duration::from_secs(60);
            while child.try_wait()?.is_none() {
                if Instant::now() >= until {
                    child.kill()?;
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            done.store(true, Ordering::Relaxed);
            helper.join().unwrap();
            return child.wait_with_output();
        }
        self.output()
    }
}

/// The player executable a user double-clicks.
#[cfg(windows)]
fn player() -> std::ffi::OsString {
    std::env::var_os("SYSTEM35_GUI_TEST_EXE")
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_System35-rs").into())
}

fn play(path: &Path, args: &[&str]) -> Output {
    Command::new(
        std::env::var_os("SYSTEM35_PLAY_TEST_EXE")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_system35").into()),
    )
    .arg("play")
    .arg(path)
    .args(args)
    .test_output()
    .unwrap()
}

#[test]
fn play_rejects_bad_or_repeated_options_without_opening_a_window() {
    for args in [
        vec!["--seed", "no"],
        vec!["--seed", "1", "--seed", "2"],
        vec!["--font"],
        vec!["--step-limit", "0"],
        vec!["--at", "message:0"],
        vec!["--at", "title"],
        vec!["--out", "frame.png"],
        vec!["--at", "title", "--out", "frame.ald"],
        vec!["--unknown", "1"],
    ] {
        let output = play(Path::new("absent-play-data"), &args);
        assert!(!output.status.success());
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(!error.contains("ALD volumes"), "{error}");
        assert!(!error.contains("No such file"), "{error}");
    }
}

#[cfg(windows)]
#[path = "../../system35-core/tests/support/mod.rs"]
mod support;

#[cfg(windows)]
#[path = "../../system35-core/tests/support/iso.rs"]
mod iso_fixture;

#[cfg(windows)]
#[test]
fn disc_only_no_argument_start_reads_runtime_and_audio_without_extracting_files() {
    use std::fs;
    let Some(runtime) = window_runtime() else {
        return;
    };
    let control = game_with_body(b"SS\x41\x7fSP\x41\x7f\x40\x7f!\x8a\x47\x7fQD\x41\x7fZZ\0");
    let mut wave = b"RIFF".to_vec();
    wave.extend(44_u32.to_le_bytes());
    wave.extend(b"WAVEfmt ");
    wave.extend(16_u32.to_le_bytes());
    wave.extend(1_u16.to_le_bytes());
    wave.extend(1_u16.to_le_bytes());
    wave.extend(8000_u32.to_le_bytes());
    wave.extend(8000_u32.to_le_bytes());
    wave.extend(1_u16.to_le_bytes());
    wave.extend(8_u16.to_le_bytes());
    wave.extend(b"data");
    wave.extend(8_u32.to_le_bytes());
    wave.extend([0, 128, 255, 64, 1, 2, 3, 4]);
    let payloads = [
        fs::read(control.0.join("testSA.ALD")).unwrap(),
        fs::read(control.0.join("testGA.ALD")).unwrap(),
        support::fixture(1, &[(b"effect.wav", &wave)], &[(1, 1)], true),
        fs::read(runtime).unwrap(),
    ];
    let names: [&[u8]; 4] = [
        b"testSA.ALD;1",
        b"testGA.ALD;1",
        b"testWA.ALD;1",
        b"SYSTEM35.EXE;1",
    ];
    let entries: Vec<_> = names
        .into_iter()
        .zip(payloads.iter().map(Vec::as_slice))
        .collect();
    let image = iso_fixture::image(&entries, false);
    let blocks = image.len() / 2048;
    let mut raw = iso_fixture::raw(&image, 0, 1);
    raw[blocks * 2352..].fill(0x11);
    let disc = control.0.join("disc");
    fs::create_dir(&disc).unwrap();
    fs::write(disc.join("DISC.img"), raw).unwrap();
    fs::write(disc.join("DISC.cue"), format!("FILE DISC.img BINARY\nTRACK 1 MODE1/2352\nINDEX 1 00:00:00\nTRACK 2 AUDIO\nINDEX 1 {:02}:{:02}:{:02}\n", blocks / 4500, blocks / 75 % 60, blocks % 75)).unwrap();
    let program = disc.join("System35-rs.exe");
    fs::copy(player(), &program).unwrap();
    let capture = control.0.join("capture");
    assert_eq!(fs::read_dir(&disc).unwrap().count(), 3);
    let output = Command::new(program)
        .current_dir(&disc)
        .env("SYSTEM35_AUDIO_CAPTURE", &capture)
        .env("SYSTEM35_AUDIO_CAPTURE_MUSIC", "1")
        .test_output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let submitted = fs::read_to_string(capture.join("submissions.tsv")).unwrap();
    assert!(submitted.contains("Some(Effect(1))"), "{submitted}");
    assert!(submitted.contains("Some(Cd(2))"), "{submitted}");
    let pcm: Vec<_> = fs::read_dir(&capture)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.extension().is_some_and(|e| e == "pcm")
                && !p.file_name().unwrap().to_string_lossy().contains("mixed")
        })
        .map(|p| fs::read(p).unwrap())
        .collect();
    // Both tiny voices can be submitted again while the quit question is
    // open. Verify every source buffer, independently of its submission count.
    assert!(pcm.len() >= 2);
    assert!(pcm.iter().any(|p| p == &[0, 128, 255, 64, 1, 2, 3, 4]));
    assert!(pcm.iter().any(|p| p.len() == 2352));
    for source in &pcm {
        if source.len() == 8 {
            assert_eq!(source, &[0, 128, 255, 64, 1, 2, 3, 4]);
        } else {
            assert_eq!(source.len(), 2352);
            assert!(source.iter().all(|b| *b == 0x11));
        }
    }
    assert_eq!(fs::read_dir(&disc).unwrap().count(), 4);
    let save_dir = disc.join("savedata");
    assert_eq!(fs::read_dir(&save_dir).unwrap().count(), 2);
    assert!(save_dir.join("system35.settings").is_file());
    let saved = fs::read(save_dir.join("testSA.ASD")).unwrap();
    let saved = system35_core::asd::Save::read(&saved).unwrap();
    assert_eq!(&saved.variables[20..22], &7u16.to_le_bytes());
    for (name, bytes) in names.into_iter().zip(&payloads) {
        assert!(
            !disc
                .join(String::from_utf8_lossy(name).split(';').next().unwrap())
                .exists()
        );
        assert!(!bytes.is_empty());
    }

    // The same data source is playable without any audio track in its CUE.
    let cue = disc.join("DISC.cue");
    let text = fs::read_to_string(&cue).unwrap();
    fs::write(&cue, text.split("TRACK 2 AUDIO").next().unwrap()).unwrap();
    let capture = control.0.join("capture-no-music");
    let output = Command::new(disc.join("System35-rs.exe"))
        .current_dir(&disc)
        .env("SYSTEM35_AUDIO_CAPTURE", &capture)
        .test_output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("notice: no music found"), "{stderr}");
    let submitted = fs::read_to_string(capture.join("submissions.tsv")).unwrap();
    assert!(submitted.contains("Some(Effect(1))"), "{submitted}");
    assert!(!submitted.contains("Some(Cd(2))"), "{submitted}");
    assert_eq!(
        fs::read(capture.join("source-00001.pcm")).unwrap(),
        [0, 128, 255, 64, 1, 2, 3, 4]
    );
    assert_eq!(fs::read_dir(&disc).unwrap().count(), 4);
}

#[cfg(windows)]
#[test]
fn the_player_is_a_gui_executable_and_the_tools_stay_on_the_console() {
    // A double-clicked player opens no console window. The tools keep the
    // console subsystem, so a shell waits for them and sees their exit code.
    let console = std::env::var_os("SYSTEM35_PLAY_TEST_EXE")
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_system35").into());
    for (executable, subsystem) in [(player(), 2), (console, 3)] {
        let help = Command::new(&executable)
            .arg("--help")
            .test_output()
            .unwrap();
        assert!(help.status.success());
        assert!(String::from_utf8_lossy(&help.stdout).contains("usage: system35 ald list"));
        let bytes = std::fs::read(&executable).unwrap();
        let pe = u32::from_le_bytes(bytes[0x3c..0x40].try_into().unwrap()) as usize;
        assert_eq!(&bytes[pe..pe + 4], b"PE\0\0");
        assert_eq!(
            u16::from_le_bytes(bytes[pe + 24 + 68..pe + 24 + 70].try_into().unwrap()),
            subsystem,
            "{executable:?}"
        );
    }
}

#[cfg(windows)]
#[test]
fn only_a_testing_build_plays_under_a_test_desktop() {
    if cfg!(feature = "testing") {
        eprintln!("SKIP release-build guard: this is a testing build");
        return;
    }
    // The guard runs before any game file is read, window opened or device used.
    let output = Command::new(
        std::env::var_os("SYSTEM35_PLAY_TEST_EXE")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_system35").into()),
    )
    .arg("play")
    .arg(std::env::temp_dir().join("system35-no-such-game"))
    .env("SYSTEM35_TEST_DESKTOP", "unused")
    .test_output()
    .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("requires a testing build"), "{stderr}");
}

#[cfg(windows)]
#[test]
fn play_opens_a_window_runs_the_vm_and_closes_on_halt() {
    use std::fs;
    if !cfg!(feature = "testing") || std::env::var_os("SYSTEM35_TEST_DESKTOP").is_none() {
        eprintln!("SKIP play window: isolated test desktop is not set");
        return;
    }
    match system35_host::font::Font::new() {
        Ok(_) => {}
        Err(system35_host::font::Error::FontUnavailable(face)) => {
            eprintln!("SKIP play: font {face} is not installed");
            return;
        }
        Err(error) => panic!("cannot initialize play font: {error}"),
    }
    let Some(runtime) = std::env::var_os("SYSTEM35_RUNTIME") else {
        eprintln!("SKIP play window: SYSTEM35_RUNTIME is not set");
        return;
    };
    let cleanup = game();
    let directory = &cleanup.0;
    let runtime = runtime.to_str().unwrap();
    let output = play(directory, &["--seed", "1", "--runtime", runtime]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read_dir(directory).unwrap().count(), 3);
    assert!(directory.join("system35.settings").is_file());
    let destination = directory.join("never.png");
    let output = play(
        directory,
        &[
            "--at",
            "message:1",
            "--out",
            destination.to_str().unwrap(),
            "--runtime",
            runtime,
        ],
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("halted before play checkpoint"));
    assert!(!destination.exists());
}

#[cfg(windows)]
struct Cleanup(std::path::PathBuf);
#[cfg(windows)]
impl Drop for Cleanup {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
        assert!(
            self.0
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("system35-play-")
        );
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

#[cfg(windows)]
fn game() -> Cleanup {
    game_with_body(b"CF\x40\x7f\x40\x7f\x44\x7f\x44\x7f\x40\x7fZZ\0")
}

#[cfg(windows)]
fn game_with_body(body: &[u8]) -> Cleanup {
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let directory = std::env::temp_dir().join(format!(
        "system35-play-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&directory).unwrap();
    let mut scenario = b"S350".to_vec();
    scenario.extend(32u32.to_le_bytes());
    scenario.extend((32 + body.len() as u32).to_le_bytes());
    scenario.resize(32, 0);
    scenario.extend(body);
    fs::write(
        directory.join("testSA.ALD"),
        support::fixture(1, &[(b"tiny.SCO", &scenario)], &[(1, 1)], true),
    )
    .unwrap();
    // This scenario never loads an image; it draws a synthetic fill.
    fs::write(
        directory.join("testGA.ALD"),
        support::fixture(1, &[(b"unused.PMS", b"")], &[(1, 1)], true),
    )
    .unwrap();
    Cleanup(directory)
}

#[cfg(windows)]
#[test]
fn no_argument_start_finds_game_and_music_and_submits_effects_to_a_capture_sink() {
    use std::fs;
    let Some(runtime) = window_runtime() else {
        return;
    };
    if let Err(system35_host::font::Error::FontUnavailable(face)) = system35_host::font::Font::new()
    {
        eprintln!("SKIP no-argument play: font {face} is not installed");
        return;
    }
    let cleanup = game_with_body(b"SS\x41\x7fSP\x41\x7f\x40\x7fSU\x8a\x7f\x8b\x7fZZ\0");
    let directory = &cleanup.0;
    let program = directory.join("System35-rs.exe");
    fs::copy(player(), &program).unwrap();
    fs::copy(runtime, directory.join("SYSTEM35.EXE")).unwrap();
    let mut wave = b"RIFF".to_vec();
    wave.extend(44_u32.to_le_bytes());
    wave.extend(b"WAVEfmt ");
    wave.extend(16_u32.to_le_bytes());
    wave.extend(1_u16.to_le_bytes());
    wave.extend(1_u16.to_le_bytes());
    wave.extend(8000_u32.to_le_bytes());
    wave.extend(8000_u32.to_le_bytes());
    wave.extend(1_u16.to_le_bytes());
    wave.extend(8_u16.to_le_bytes());
    wave.extend(b"data");
    wave.extend(8_u32.to_le_bytes());
    wave.extend([0, 128, 255, 64, 1, 2, 3, 4]);
    fs::write(
        directory.join("testWA.ALD"),
        support::fixture(1, &[(b"effect.wav", &wave)], &[(1, 1)], true),
    )
    .unwrap();
    fs::create_dir(directory.join("bgm")).unwrap();
    fs::write(directory.join("bgm/Track02.wav"), wave).unwrap();
    // As if double-clicked: there is no console, so notices would go to a
    // log. This complete game has none, and an empty log is removed.
    let output = Command::new(&program)
        .current_dir(directory)
        .env("SYSTEM35_AUDIO_CAPTURE", directory.join("audio"))
        .env("SYSTEM35_TEST_NO_TERMINAL", "1")
        .test_output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !directory.join("system35.log").exists(),
        "{:?}",
        fs::read_to_string(directory.join("system35.log"))
    );
    let submissions = fs::read_to_string(directory.join("audio/submissions.tsv")).unwrap();
    assert!(submissions.contains("Some(Effect(1))"), "{submissions}");
    assert!(submissions.contains("Some(Cd(2))"), "{submissions}");
}

#[cfg(windows)]
#[test]
fn a_failed_output_device_stops_sound_once_and_the_game_continues() {
    use std::fs;
    let Some(runtime) = window_runtime() else {
        return;
    };
    if let Err(system35_host::font::Error::FontUnavailable(face)) = system35_host::font::Font::new()
    {
        eprintln!("SKIP device failure: font {face} is not installed");
        return;
    }
    let cleanup = game_with_body(b"SS\x41\x7fSP\x41\x7f\x40\x7fSU\x8a\x7f\x8b\x7fSS\x40\x7fZZ\0");
    let directory = &cleanup.0;
    let mut wave = b"RIFF".to_vec();
    wave.extend(8_036_u32.to_le_bytes());
    wave.extend(b"WAVEfmt ");
    wave.extend(16_u32.to_le_bytes());
    wave.extend(1_u16.to_le_bytes());
    wave.extend(1_u16.to_le_bytes());
    wave.extend(8000_u32.to_le_bytes());
    wave.extend(8000_u32.to_le_bytes());
    wave.extend(1_u16.to_le_bytes());
    wave.extend(8_u16.to_le_bytes());
    wave.extend(b"data");
    wave.extend(8_000_u32.to_le_bytes());
    wave.resize(8_044, 128);
    fs::write(
        directory.join("testWA.ALD"),
        support::fixture(1, &[(b"effect.wav", &wave)], &[(1, 1)], true),
    )
    .unwrap();
    fs::create_dir(directory.join("bgm")).unwrap();
    fs::write(directory.join("bgm/Track02.wav"), &wave).unwrap();
    let capture = directory.join("audio");
    fs::create_dir(&capture).unwrap();
    fs::write(capture.join("fail-writes"), b"").unwrap();
    let output = Command::new(
        std::env::var_os("SYSTEM35_PLAY_TEST_EXE")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_system35").into()),
    )
    .arg("play")
    .arg(directory)
    .args(["--runtime", runtime.to_str().unwrap()])
    .env("SYSTEM35_AUDIO_CAPTURE", &capture)
    .test_output()
    .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert_eq!(
        stderr.matches("notice: audio output stopped").count(),
        1,
        "{stderr}"
    );
}

#[cfg(windows)]
#[test]
fn a_reset_completion_can_close_the_replacement_effect_at_the_handler_epilogue() {
    use std::fs;
    let Some(runtime) = window_runtime() else {
        return;
    };
    if let Err(system35_host::font::Error::FontUnavailable(face)) = system35_host::font::Font::new()
    {
        eprintln!("SKIP effect completion: font {face} is not installed");
        return;
    }
    let mut body = b"SP\x41\x7f\x40\x7fSP\x41\x7f\x41\x7fSU\x8a\x7f\x8b\x7f{\x8a\x7f".to_vec();
    let target = 32 + body.len() as u32 + 4 + 3;
    body.extend(target.to_le_bytes());
    // The assertion branch returns through an empty stack if SU is nonzero.
    body.extend(b"%\x40\x7fZZ\0");
    let cleanup = game_with_body(&body);
    let mut wave = b"RIFF".to_vec();
    wave.extend(22_086_u32.to_le_bytes());
    wave.extend(b"WAVEfmt ");
    wave.extend(16_u32.to_le_bytes());
    wave.extend(1_u16.to_le_bytes());
    wave.extend(1_u16.to_le_bytes());
    wave.extend(22_050_u32.to_le_bytes());
    wave.extend(22_050_u32.to_le_bytes());
    wave.extend(1_u16.to_le_bytes());
    wave.extend(8_u16.to_le_bytes());
    wave.extend(b"data");
    wave.extend(22_050_u32.to_le_bytes());
    wave.resize(22_094, 128);
    fs::write(
        cleanup.0.join("testWA.ALD"),
        support::fixture(1, &[(b"silence.wav", &wave)], &[(1, 1)], true),
    )
    .unwrap();
    let output = play(&cleanup.0, &["--runtime", runtime.to_str().unwrap()]);
    assert!(
        output.status.success(),
        "replacement must be inactive after the queued reset completion: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(windows)]
#[test]
fn play_requires_a_matching_runtime_before_opening_the_window() {
    if !cfg!(feature = "testing") {
        eprintln!("SKIP runtime startup regression: testing build is required");
        return;
    }
    // A window on this refused desktop fails with a desktop error, so only a
    // runtime check made before the window can produce the runtime errors.
    let play = |path: &Path, args: &[&str]| {
        Command::new(
            std::env::var_os("SYSTEM35_PLAY_TEST_EXE")
                .unwrap_or_else(|| env!("CARGO_BIN_EXE_system35").into()),
        )
        .arg("play")
        .arg(path)
        .args(args)
        .env("SYSTEM35_TEST_DESKTOP", "Default")
        .test_output()
        .unwrap()
    };
    let cleanup = game();
    let directory = &cleanup.0;
    for invalid in [false, true] {
        if invalid {
            std::fs::write(directory.join("SYSTEM35.EXE"), b"another build").unwrap();
        }
        let output = play(directory, &[]);
        assert!(
            !output.status.success(),
            "missing matching runtime must fail before play"
        );
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains("--runtime"), "{error}");
        assert!(!error.contains("SYSTEM35_TEST_DESKTOP"), "{error}");
    }
    let wrong = directory.join("SYSTEM35.EXE");
    let output = play(directory, &["--runtime", wrong.to_str().unwrap()]);
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(error.contains("expected Japanese System 3.5"), "{error}");
    assert!(error.contains("ac99fbcd"), "{error}");
}

#[cfg(windows)]
fn window_runtime() -> Option<std::path::PathBuf> {
    if !cfg!(feature = "testing") || std::env::var_os("SYSTEM35_TEST_DESKTOP").is_none() {
        eprintln!("SKIP play window: isolated testing build is required");
        return None;
    }
    let Some(runtime) = std::env::var_os("SYSTEM35_RUNTIME") else {
        eprintln!("SKIP play window: SYSTEM35_RUNTIME is not set");
        return None;
    };
    Some(runtime.into())
}

#[cfg(windows)]
fn check_expression(body: &mut Vec<u8>, expression: &[u8], failures: &mut Vec<usize>) {
    body.push(b'{');
    body.extend(expression);
    failures.push(body.len());
    body.extend([0; 4]);
}
#[cfg(windows)]
fn finish_checks(body: &mut Vec<u8>, failures: &[usize]) {
    body.extend(b"ZZ\0");
    let fail = (32 + body.len()) as u32;
    body.extend(b"%\x40\x7f"); // An empty return stack is an assertion failure.
    for &at in failures {
        body[at..at + 4].copy_from_slice(&fail.to_le_bytes());
    }
}

#[cfg(windows)]
#[test]
fn play_uses_real_asd_files_for_full_copy_partial_and_timestamp_commands() {
    let Some(runtime) = window_runtime() else {
        return;
    };
    let mut body = b"!\x8a\x47\x7fQD\x41\x7f{\x80\x7f".to_vec();
    let loaded = body.len();
    body.extend([0; 4]);
    body.extend(b"!\x8a\x49\x7fLD\x41\x7f%\x40\x7f");
    let target = (32 + body.len()) as u32;
    body[loaded..loaded + 4].copy_from_slice(&target.to_le_bytes());
    let mut failures = Vec::new();
    check_expression(&mut body, b"\x8a\x47\x7b\x7f", &mut failures);
    body.extend(b"QC\x42\x7f\x41\x7f");
    check_expression(&mut body, b"\x80\x41\x7b\x7f", &mut failures);
    body.extend(b"!\x8a\x49\x7fQP\x42\x7f\x8a\x7f\x41\x7f");
    check_expression(&mut body, b"\x80\x41\x7b\x7f", &mut failures);
    body.extend(b"!\x8a\x40\x7fLP\x42\x7f\x8a\x7f\x41\x7f");
    check_expression(&mut body, b"\x8a\x49\x7b\x7f", &mut failures);
    body.extend(b"QT\x42\x7f\x94\x7f");
    check_expression(&mut body, b"\x94\x7f", &mut failures);
    finish_checks(&mut body, &failures);
    let fixture = game_with_body(&body);
    let output = play(&fixture.0, &["--runtime", runtime.to_str().unwrap()]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    for (name, expected) in [("testSA.ASD", 7u16), ("testSB.ASD", 9)] {
        let bytes = std::fs::read(fixture.0.join(name)).unwrap();
        let saved = system35_core::asd::Save::read(&bytes).unwrap();
        assert_eq!(&saved.variables[20..22], &expected.to_le_bytes());
    }
}

#[cfg(windows)]
#[test]
fn a_saved_font_missing_on_this_machine_falls_back_and_the_game_runs() {
    let Some(runtime) = window_runtime() else {
        return;
    };
    let fixture = game();
    let settings = fixture.0.join("system35.settings");
    std::fs::write(&settings, "FontName=System35 Missing Face\nWindowType=2\n").unwrap();
    let output = play(&fixture.0, &["--runtime", runtime.to_str().unwrap()]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(
        stderr.contains("notice: font System35 Missing Face is unavailable"),
        "{stderr}"
    );
    let saved = std::fs::read_to_string(&settings).unwrap();
    assert!(saved.contains("FontName=System35 Missing Face"), "{saved}");
    assert!(saved.contains("WindowType=2"), "{saved}");
}

#[cfg(windows)]
#[test]
fn hand_edited_settings_are_read_and_an_unreadable_file_is_not_replaced() {
    let Some(runtime) = window_runtime() else {
        return;
    };
    let fixture = game();
    let settings = fixture.0.join("system35.settings");
    std::fs::write(&settings, "\u{feff}WindowType = 2\r\nFutureKey=1\r\n").unwrap();
    let output = play(&fixture.0, &["--runtime", runtime.to_str().unwrap()]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(!stderr.contains("cannot read settings"), "{stderr}");
    let saved = std::fs::read_to_string(&settings).unwrap();
    assert!(saved.contains("WindowType=2"), "{saved}");

    let unreadable = format!("WindowType=2\n{}\n", "#".repeat(5000));
    std::fs::write(&settings, &unreadable).unwrap();
    let output = play(&fixture.0, &["--runtime", runtime.to_str().unwrap()]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("cannot read settings"), "{stderr}");
    assert_eq!(std::fs::read_to_string(&settings).unwrap(), unreadable);
}

#[cfg(windows)]
#[test]
fn a_player_without_a_console_writes_its_notices_to_a_log() {
    let Some(runtime) = window_runtime() else {
        return;
    };
    let fixture = game();
    let log = fixture.0.join("system35.log");
    let detached = || {
        Command::new(
            std::env::var_os("SYSTEM35_PLAY_TEST_EXE")
                .unwrap_or_else(|| env!("CARGO_BIN_EXE_system35").into()),
        )
        .arg("play")
        .arg(&fixture.0)
        .args(["--runtime", runtime.to_str().unwrap()])
        .env("SYSTEM35_TEST_NO_TERMINAL", "1")
        .test_output()
        .unwrap()
    };
    std::fs::write(
        fixture.0.join("system35.settings"),
        format!("WindowType=2\n{}\n", "#".repeat(5000)),
    )
    .unwrap();
    let output = detached();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(!stderr.contains("cannot read settings"), "{stderr}");
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.contains("notice: cannot read settings"), "{text}");
    assert!(text.contains("notice: no music found"), "{text}");

    let output = play(&fixture.0, &["--runtime", runtime.to_str().unwrap()]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("notice: cannot read settings"), "{stderr}");
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        text,
        "a console run keeps the log"
    );
}

#[cfg(windows)]
#[test]
fn unwritable_saves_return_255_report_once_and_keep_the_game_running() {
    let Some(runtime) = window_runtime() else {
        return;
    };
    let mut body = Vec::new();
    let mut failures = Vec::new();
    for _ in 0..2 {
        body.extend(b"QD\x41\x7f");
        check_expression(&mut body, b"\x80\x00\xff\x7b\x7f", &mut failures);
    }
    finish_checks(&mut body, &failures);
    let fixture = game_with_body(&body);
    let path = fixture.0.join("testSA.ASD");
    std::fs::write(&path, b"existing save").unwrap();
    // An unreadable settings file is a different kind of failure and must
    // not use up the save notice.
    let settings = fixture.0.join("system35.settings");
    std::fs::write(&settings, "#".repeat(5000)).unwrap();
    let original = std::fs::metadata(&path).unwrap().permissions();
    let mut permissions = original.clone();
    permissions.set_readonly(true);
    std::fs::set_permissions(&path, permissions).unwrap();
    let output = play(&fixture.0, &["--runtime", runtime.to_str().unwrap()]);
    std::fs::set_permissions(&path, original).unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert_eq!(
        stderr.matches("notice: save operation failed").count(),
        1,
        "{stderr}"
    );
    assert_eq!(
        stderr.matches("notice: cannot read settings").count(),
        1,
        "{stderr}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"existing save");
    assert!(settings.is_file());
}

#[cfg(windows)]
#[test]
fn play_autodiscovery_skips_a_wrong_nearby_runtime_for_a_matching_parent() {
    let Some(runtime) = window_runtime() else {
        return;
    };
    let cleanup = game();
    let data = cleanup.0.join("data");
    std::fs::create_dir(&data).unwrap();
    for name in ["testSA.ALD", "testGA.ALD"] {
        std::fs::rename(cleanup.0.join(name), data.join(name)).unwrap();
    }
    std::fs::write(data.join("SYSTEM35.EXE"), b"another build").unwrap();
    std::fs::copy(runtime, cleanup.0.join("SYSTEM35.EXE")).unwrap();
    let output = play(&data, &[]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(windows)]
#[test]
fn play_reports_unknown_ce_and_continues_to_halt() {
    let Some(runtime) = window_runtime() else {
        return;
    };
    let mut body = b"CE".to_vec();
    for value in [0, 0, 0, 0, 0, 0, 5, 0, 0] {
        body.extend([0x40 + value, 0x7f]);
    }
    body.extend(b"ZZ\0");
    let cleanup = game_with_body(&body);
    let output = play(&cleanup.0, &["--runtime", runtime.to_str().unwrap()]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("notice: CE effect 5"));
}

#[cfg(windows)]
#[test]
fn play_enters_a_menu_when_the_desktop_rejects_cursor_queries() {
    use std::time::Duration;
    let Some(runtime) = window_runtime() else {
        return;
    };
    if let Err(system35_host::font::Error::FontUnavailable(face)) = system35_host::font::Font::new()
    {
        eprintln!("SKIP play menu: font {face} is not installed");
        return;
    }
    // One option whose label is the halt right after the menu end.
    let mut body = b"$".to_vec();
    body.extend((32u32 + 9).to_le_bytes());
    body.extend(b"\x82\xa0$]ZZ\0");
    let cleanup = game_with_body(&body);
    let frame = cleanup.0.join("menu.png");
    // The checkpoint keeps the window open until it is closed. Its stderr
    // line is the success signal; the child is stopped afterwards.
    let mut child = Command::new(
        std::env::var_os("SYSTEM35_PLAY_TEST_EXE")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_system35").into()),
    )
    .arg("play")
    .arg(&cleanup.0)
    .args(["--at", "choice:1", "--out"])
    .arg(&frame)
    .arg("--runtime")
    .arg(&runtime)
    .stderr(std::process::Stdio::piped())
    .spawn()
    .unwrap();
    let stderr = child.stderr.take().unwrap();
    let (sender, receiver) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        use std::io::BufRead;
        let mut text = String::new();
        for line in std::io::BufReader::new(stderr).lines() {
            let line = line.unwrap();
            if line.starts_with("checkpoint:") {
                let _ = sender.send(());
            }
            text.push_str(&line);
            text.push('\n');
        }
        text
    });
    let reached = receiver.recv_timeout(Duration::from_secs(60)).is_ok();
    if child.try_wait().unwrap().is_none() {
        child.kill().unwrap();
    }
    child.wait().unwrap();
    let text = reader.join().unwrap();
    assert!(reached, "{text}");
    assert!(std::fs::metadata(&frame).unwrap().len() > 0, "{text}");
}
