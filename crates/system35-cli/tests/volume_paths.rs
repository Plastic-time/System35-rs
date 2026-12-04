use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

#[path = "../../system35-core/tests/support/mod.rs"]
mod support;
use support::fixture;

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().canonicalize().unwrap();
        loop {
            let path = root.join(format!(
                "system35-volume-paths-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("{error}"),
            }
        }
    }

    fn input(
        &self,
        directory: &str,
        name: impl AsRef<OsStr>,
        volume: u8,
        entry_name: &[u8],
        links: &[(u8, u16)],
    ) -> PathBuf {
        let directory = self.0.join(directory);
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join(name.as_ref());
        fs::write(&path, fixture(volume, &[(entry_name, b"abc")], links, true)).unwrap();
        path
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn list(inputs: &[&Path]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_system35"))
        .args(["ald", "list"])
        .args(inputs)
        .output()
        .unwrap()
}

fn failure(result: Output, message: &str, inputs: &[&Path]) {
    assert!(!result.status.success(), "{result:?}");
    assert!(result.stdout.is_empty(), "{result:?}");
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.contains(message), "{stderr}");
    for input in inputs {
        assert!(stderr.contains(&*input.to_string_lossy()), "{stderr}");
    }
}

#[test]
fn rejects_mixed_resource_prefixes_with_both_paths_and_prefixes() {
    let dir = TestDir::new();
    let a = dir.input("", "demoSA.ald", 1, b"scenario", &[(1, 1)]);
    let b = dir.input("", "demoGB.ald", 2, b"image", &[(2, 1)]);
    let result = list(&[&a, &b]);
    assert!(String::from_utf8_lossy(&result.stderr).contains("demoS"));
    assert!(String::from_utf8_lossy(&result.stderr).contains("demoG"));
    failure(result, "mixed ALD prefixes", &[&a, &b]);
}

#[test]
fn rejects_different_game_prefixes_even_when_the_link_tables_agree() {
    let dir = TestDir::new();
    let links = [(1, 1), (2, 1)];
    let a = dir.input("", "firstGA.ald", 1, b"a", &links);
    let b = dir.input("", "secondGB.ald", 2, b"b", &links);
    failure(list(&[&a, &b]), "mixed ALD prefixes", &[&a, &b]);
}

#[test]
fn conflicting_tables_report_both_input_paths() {
    let dir = TestDir::new();
    let a = dir.input("", "demoGA.ald", 1, b"a", &[(1, 1), (2, 1)]);
    let b = dir.input("", "demoGB.ald", 2, b"b", &[(1, 2), (2, 1)]);
    failure(list(&[&a, &b]), "conflicting ALD link 0", &[&a, &b]);
}

#[test]
fn duplicate_slots_report_both_input_paths() {
    let dir = TestDir::new();
    let a = dir.input("first", "demoGA.ald", 1, b"a", &[(1, 1)]);
    let duplicate = dir.input("second", "demoGA.ald", 1, b"b", &[(1, 1)]);
    failure(
        list(&[&a, &duplicate]),
        "duplicate ALD volume 1",
        &[&a, &duplicate],
    );
}

#[test]
fn missing_volume_reports_the_supplied_path() {
    let dir = TestDir::new();
    let a = dir.input("", "demoGA.ald", 1, b"a", &[(1, 1), (2, 1)]);
    failure(list(&[&a]), "missing volume 2", &[&a]);
}

#[test]
fn invalid_volume_names_and_extensions_report_the_input_path() {
    let dir = TestDir::new();
    for (name, message) in [
        ("demo7.ald", "volume letter"),
        ("demoGA.bin", "expected an .ald file"),
        ("demoGA", "expected an .ald file"),
    ] {
        let path = dir.input("", name, 1, b"a", &[(1, 1)]);
        failure(list(&[&path]), message, &[&path]);
    }
}

#[test]
fn accepts_unicode_prefixes_and_mixed_case_extensions_across_directories() {
    let dir = TestDir::new();
    let links = [(1, 1), (2, 1)];
    let a = dir.input("first", "鬼畜王GA.aLd", 1, b"a", &links);
    let b = dir.input("second", "鬼畜王Gb.AlD", 2, b"b", &links);
    let result = list(&[&a, &b]);
    assert!(result.status.success(), "{result:?}");
    let stdout = String::from_utf8(result.stdout).unwrap();
    assert!(stdout.starts_with("0\t1\ta\t"), "{stdout}");
    assert!(stdout.contains("\n1\t2\tb\t"), "{stdout}");
}

#[cfg(unix)]
#[test]
fn accepts_shift_jis_filename_bytes_that_are_not_utf8() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let dir = TestDir::new();
    let links = [(1, 1), (2, 1)];
    let a = dir.input(
        "first",
        OsString::from_vec(b"\x8b\x53\x92\x7b\x89\xa4GA.aLd".to_vec()),
        1,
        b"a",
        &links,
    );
    let b = dir.input(
        "second",
        OsString::from_vec(b"\x8b\x53\x92\x7b\x89\xa4Gb.AlD".to_vec()),
        2,
        b"b",
        &links,
    );
    let result = list(&[&a, &b]);
    assert!(result.status.success(), "{result:?}");
    assert_eq!(String::from_utf8(result.stdout).unwrap().lines().count(), 2);
}
