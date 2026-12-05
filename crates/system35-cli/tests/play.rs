#![cfg(feature = "desktop")]

use std::path::Path;
use std::process::{Command, Output};

fn play(path: &Path, args: &[&str]) -> Output {
    Command::new(
        std::env::var_os("SYSTEM35_PLAY_TEST_EXE")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_system35").into()),
    )
    .arg("play")
    .arg(path)
    .args(args)
    .output()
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
    assert_eq!(fs::read_dir(directory).unwrap().count(), 2);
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
fn play_requires_a_matching_runtime_before_opening_the_window() {
    if !cfg!(feature = "testing") || std::env::var_os("SYSTEM35_TEST_DESKTOP").is_none() {
        eprintln!("SKIP runtime startup regression: isolated testing build is required");
        return;
    }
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
        assert!(!error.contains("OpenDesktop"), "{error}");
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
