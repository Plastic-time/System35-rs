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
                "system35-test-{}-{}",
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
    fn input(&self, names: &[&[u8]]) -> PathBuf {
        let path = self.0.join("sampleA.ald");
        let records: Vec<_> = names
            .iter()
            .map(|&name| (name, b"abc".as_slice()))
            .collect();
        let links: Vec<_> = (1..=names.len()).map(|index| (1, index as u16)).collect();
        fs::write(&path, fixture(1, &records, &links, true)).unwrap();
        path
    }
    fn out(&self) -> PathBuf {
        self.0.join("out")
    }
    fn extract(&self, input: &Path) -> Command {
        let mut command = cli("extract");
        command.arg(input).arg(self.out());
        command
    }
}
impl Drop for TestDir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
fn cli(action: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_system35"));
    command.args(["ald", action]);
    command
}
fn failed(result: Output, text: &str) {
    assert!(!result.status.success(), "{result:?}");
    assert!(
        String::from_utf8_lossy(&result.stderr).contains(text),
        "{result:?}"
    );
}

#[test]
fn lists_all_metadata_and_preserves_half_width_katakana_and_sjis_trail_backslash() {
    let dir = TestDir::new();
    let input = dir.input(&[b"\xbd\xc0\xb0\xc4.SCO", b"assets\\\x83\x5c.bin"]);
    let result = cli("list").arg(&input).output().unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(
        String::from_utf8(result.stdout).unwrap(),
        "0\t1\tｽﾀｰﾄ.SCO\t3\t544\t32\t123456789\n1\t1\tassets\\ソ.bin\t3\t800\t32\t123456789\n"
    );
    let result = dir
        .extract(&input)
        .args(["--name", "assets\\ソ.bin"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(
        fs::read(dir.out().join("assets").join("ソ.bin")).unwrap(),
        b"abc"
    );
    assert!(!dir.out().join("ｽﾀｰﾄ.SCO").exists());
}

#[test]
fn selects_unique_decoded_names_and_rejects_lossy_or_ambiguous_names() {
    let dir = TestDir::new();
    let input = dir.input(&[b"a", b"A"]);
    for name in ["missing", "あ😀"] {
        let result = dir.extract(&input).args(["--name", name]).output().unwrap();
        assert!(!result.status.success());
        assert!(!dir.out().exists());
    }
    let input = dir.input(&[b"a", b"a"]);
    failed(
        dir.extract(&input).args(["--name", "a"]).output().unwrap(),
        "more than one entry",
    );
    assert!(!dir.out().exists());
    let input = dir.input(&[b"valid", b"\x81"]);
    failed(
        dir.extract(&input).output().unwrap(),
        "cannot decode entry name",
    );
    assert!(!dir.out().exists());
    let result = dir
        .extract(&input)
        .args(["--name", "valid"])
        .output()
        .unwrap();
    assert!(result.status.success());
}

#[test]
fn rejects_traversal_and_windows_aliases_before_creating_any_output() {
    let dir = TestDir::new();
    let unsafe_names: &[&[u8]] = &[
        b"../bad",
        b"..\\bad",
        b".",
        b"..",
        b"/bad",
        b"\\bad",
        b"C:bad",
        b"a:stream",
        b"CON.txt",
        b"com1",
        b"LPT9.log",
        b"a.",
        b"a ",
        b"a//b",
        b"a\\\\b",
        b"a/./b",
        b"a/../b",
        b"x\n",
        b"x\t",
        b"a?b",
        b"a*b",
        b"a|b",
        b"a<b",
        b"a>b",
        b"a\"b",
    ];
    for name in unsafe_names {
        let input = dir.input(&[b"safe", name]);
        failed(dir.extract(&input).output().unwrap(), "unsafe entry path");
        assert!(!dir.out().exists(), "{name:?}");
    }
}

#[test]
fn rejects_case_and_file_directory_collisions_in_both_orders() {
    let dir = TestDir::new();
    let cases: &[(&[u8], &[u8])] = &[
        (b"a", b"A"),
        (b"a", b"A/b"),
        (b"a/b", b"A"),
        (b"x/a", b"X/b"),
        (b"x/a", b"x\\A"),
        (b"same", b"same"),
    ];
    for &(left, right) in cases {
        for names in [
            [b"safe".as_slice(), left, right],
            [b"safe".as_slice(), right, left],
        ] {
            let input = dir.input(&names);
            failed(
                dir.extract(&input).output().unwrap(),
                "output path collision",
            );
            assert!(!dir.out().exists());
        }
    }
    let input = dir.input(&[b"x/a", b"x\\b"]);
    let result = dir.extract(&input).output().unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(fs::read(dir.out().join("x/a")).unwrap(), b"abc");
    assert_eq!(fs::read(dir.out().join("x/b")).unwrap(), b"abc");
}

#[test]
fn rejects_a_collision_without_decoding_later_entries() {
    let dir = TestDir::new();
    let input = dir.input(&[b"same", b"same", b"\x81"]);
    failed(
        dir.extract(&input).output().unwrap(),
        "output path collision",
    );
    assert!(!dir.out().exists());
}

#[test]
fn checks_existing_destinations_before_writing_and_never_overwrites() {
    let dir = TestDir::new();
    fs::create_dir(dir.out()).unwrap();
    fs::write(dir.out().join("later"), b"keep").unwrap();
    let input = dir.input(&[b"first", b"later"]);
    failed(dir.extract(&input).output().unwrap(), "already exists");
    assert!(!dir.out().join("first").exists());
    assert_eq!(fs::read(dir.out().join("later")).unwrap(), b"keep");
    fs::write(dir.out().join("block"), b"keep").unwrap();
    let input = dir.input(&[b"first", b"block/child"]);
    failed(dir.extract(&input).output().unwrap(), "already exists");
    assert!(!dir.out().join("first").exists());
}

#[test]
fn lists_and_extracts_interleaved_volumes_and_reports_footer_mismatch() {
    let dir = TestDir::new();
    let a = dir.0.join("集GA.ALD");
    let b = dir.0.join("集GB.ALD");
    let links = [(2, 1), (0, 0), (1, 1)];
    fs::write(&a, fixture(1, &[(b"a", b"one")], &links, true)).unwrap();
    fs::write(&b, fixture(1, &[(b"b", b"two")], &links, true)).unwrap();
    failed(cli("list").arg(&a).output().unwrap(), "missing volume 2");
    let listed = cli("list").args([&b, &a]).output().unwrap();
    assert!(listed.status.success(), "{listed:?}");
    assert_eq!(
        String::from_utf8(listed.stdout).unwrap(),
        "0\t2\tb\t3\t544\t32\t123456789\n2\t1\ta\t3\t544\t32\t123456789\n"
    );
    assert!(
        String::from_utf8_lossy(&listed.stderr)
            .contains("ALD_FOOTER_VOLUME_MISMATCH: slot volume 2, footer volume 1")
    );
    let result = cli("extract").args([&a, &b, &dir.out()]).output().unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(fs::read(dir.out().join("a")).unwrap(), b"one");
    assert_eq!(fs::read(dir.out().join("b")).unwrap(), b"two");
}

#[test]
fn rejects_bad_arguments_and_malformed_input_without_output() {
    let dir = TestDir::new();
    for args in [
        vec![],
        vec!["ald"],
        vec!["ald", "extract"],
        vec!["ald", "list"],
    ] {
        assert!(
            !Command::new(env!("CARGO_BIN_EXE_system35"))
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    let help = Command::new(env!("CARGO_BIN_EXE_system35"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(help.status.success());
    let input = dir.input(&[b"a"]);
    fs::write(&input, b"bad").unwrap();
    failed(
        dir.extract(&input).output().unwrap(),
        "truncated sector-pointer table",
    );
    assert!(!dir.out().exists());
}

#[cfg(unix)]
#[test]
fn refuses_symlink_parents_and_destinations() {
    use std::os::unix::fs::symlink;
    let dir = TestDir::new();
    let outside = dir.0.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::create_dir(dir.out()).unwrap();
    symlink(&outside, dir.out().join("sub")).unwrap();
    let input = dir.input(&[b"first", b"sub/file"]);
    failed(dir.extract(&input).output().unwrap(), "unsafe");
    assert!(!dir.out().join("first").exists());
    assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
}

#[cfg(windows)]
#[test]
fn refuses_directory_junctions_before_writing() {
    let dir = TestDir::new();
    let outside = dir.0.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::create_dir(dir.out()).unwrap();
    let junction = dir.out().join("sub");
    assert!(
        Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&junction)
            .arg(&outside)
            .output()
            .unwrap()
            .status
            .success()
    );
    let input = dir.input(&[b"first", b"sub/file"]);
    failed(dir.extract(&input).output().unwrap(), "unsafe");
    assert!(!dir.out().join("first").exists());
    assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
    fs::remove_dir(junction).unwrap();
}

#[test]
fn rejects_option_shaped_positionals_even_when_the_archive_exists() {
    let dir = TestDir::new();
    fs::write(
        dir.0.join("--sampleA.ald"),
        fixture(1, &[(b"a", b"abc")], &[(1, 1)], true),
    )
    .unwrap();
    let result = cli("extract")
        .current_dir(&dir.0)
        .args(["--sampleA.ald", "out"])
        .output()
        .unwrap();
    failed(result, "usage: system35");
    assert!(!dir.out().exists());
}

#[test]
fn reports_a_missing_unicode_selection_without_lossy_fallback() {
    let dir = TestDir::new();
    let input = dir.input(&[b"a"]);
    failed(
        dir.extract(&input)
            .args(["--name", "あ😀"])
            .output()
            .unwrap(),
        "no entry named",
    );
    assert!(!dir.out().exists());
}

#[test]
fn rejects_overlong_components_and_total_paths_before_writing() {
    let dir = TestDir::new();
    let long = vec![b'a'; 256];
    let input = dir.input(&[b"first", &long]);
    failed(
        dir.extract(&input).output().unwrap(),
        "component exceeds 255 UTF-16",
    );
    assert!(!dir.out().exists());
    let deep = ("a".repeat(199) + "/").repeat(164) + "last";
    let input = dir.input(&[b"first", deep.as_bytes()]);
    failed(
        dir.extract(&input).output().unwrap(),
        "total output path exceeds",
    );
    assert!(!dir.out().exists());
    let max = vec![b'b'; 255];
    let input = dir.input(&[&max]);
    let result = dir.extract(&input).output().unwrap();
    assert!(result.status.success(), "{result:?}");
}

#[test]
fn selects_noncanonical_shift_jis_names_and_refuses_decoded_duplicates() {
    let dir = TestDir::new();
    let input = dir.input(&[b"\x87\x90.bin"]);
    let result = dir
        .extract(&input)
        .args(["--name", "≒.bin"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    assert!(String::from_utf8_lossy(&result.stderr).contains("selected ALD link 0"));
    assert_eq!(fs::read(dir.out().join("≒.bin")).unwrap(), b"abc");
    fs::remove_dir_all(dir.out()).unwrap();
    let input = dir.input(&[b"\xed\x40.bin"]);
    let result = dir
        .extract(&input)
        .args(["--name", "纊.bin"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    fs::remove_dir_all(dir.out()).unwrap();

    let input = dir.input(&[b"\x87\x90.bin", b"\x81\xe0.bin"]);
    failed(
        dir.extract(&input)
            .args(["--name", "≒.bin"])
            .output()
            .unwrap(),
        "more than one entry",
    );
    assert!(!dir.out().exists());
    for index in ["0", "1"] {
        let result = dir
            .extract(&input)
            .args(["--link", index])
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        assert!(
            String::from_utf8_lossy(&result.stderr).contains(&format!("selected ALD link {index}"))
        );
        assert_eq!(fs::read(dir.out().join("≒.bin")).unwrap(), b"abc");
        fs::remove_dir_all(dir.out()).unwrap();
    }
    failed(
        dir.extract(&input).args(["--link", "2"]).output().unwrap(),
        "no entry at ALD link 2",
    );
    assert!(!dir.out().exists());
}

#[test]
fn link_selection_uses_global_indices_including_holes() {
    let dir = TestDir::new();
    let input = dir.0.join("sampleA.ald");
    fs::write(
        &input,
        fixture(1, &[(b"a", b"one")], &[(0, 0), (1, 1)], true),
    )
    .unwrap();
    failed(
        dir.extract(&input).args(["--link", "0"]).output().unwrap(),
        "no entry at ALD link 0",
    );
    let result = dir.extract(&input).args(["--link", "1"]).output().unwrap();
    assert!(result.status.success(), "{result:?}");
    assert!(String::from_utf8_lossy(&result.stderr).contains("selected ALD link 1"));
}

#[cfg(windows)]
#[test]
fn canonicalizes_root_aliases_for_absolute_and_relative_spellings() {
    let dir = TestDir::new();
    let actual = dir.0.join("actual");
    let alias = dir.0.join("alias");
    fs::create_dir(&actual).unwrap();
    assert!(
        Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&alias)
            .arg(&actual)
            .output()
            .unwrap()
            .status
            .success()
    );
    let input = dir.input(&[b"a"]);
    for output in [alias.join("out"), PathBuf::from("alias/out")] {
        let result = cli("extract")
            .current_dir(&dir.0)
            .arg(&input)
            .arg(&output)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        assert_eq!(fs::read(actual.join("out/a")).unwrap(), b"abc");
        fs::remove_file(actual.join("out/a")).unwrap();
    }
    let result = cli("extract").arg(&input).arg(&alias).output().unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(fs::read(actual.join("a")).unwrap(), b"abc");
    fs::remove_dir(alias).unwrap();
}

#[cfg(unix)]
#[test]
fn canonicalizes_symlink_output_roots() {
    let dir = TestDir::new();
    let actual = dir.0.join("actual");
    let alias = dir.0.join("alias");
    fs::create_dir(&actual).unwrap();
    std::os::unix::fs::symlink(&actual, &alias).unwrap();
    let input = dir.input(&[b"a"]);
    for output in [alias.join("out"), PathBuf::from("alias/out")] {
        let result = cli("extract")
            .current_dir(&dir.0)
            .arg(&input)
            .arg(&output)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        assert_eq!(fs::read(actual.join("out/a")).unwrap(), b"abc");
        fs::remove_file(actual.join("out/a")).unwrap();
    }
}

#[test]
fn replacement_character_does_not_select_an_undecodable_raw_name() {
    let dir = TestDir::new();
    let input = dir.input(&[b"\x81", b"a"]);
    let result = dir
        .extract(&input)
        .args(["--name", "\u{FFFD}"])
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&result.stderr).contains("selected ALD link"));
    failed(result, "no entry named");
    assert!(!dir.out().exists());
    failed(
        dir.extract(&input).args(["--link", "0"]).output().unwrap(),
        "cannot decode entry name",
    );
    assert!(!dir.out().exists());
    let result = dir.extract(&input).args(["--name", "a"]).output().unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(fs::read(dir.out().join("a")).unwrap(), b"abc");
}
