use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

#[path = "../../system35-core/tests/support/mod.rs"]
mod support;

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let path = std::env::temp_dir().join(format!(
                "system35-sco-cli-{}-{}",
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
    fn archive(
        &self,
        suffix: char,
        id: u32,
        body: &[u8],
        names: &[&[u8]],
        links: &[(u8, u16)],
    ) -> PathBuf {
        let mut page = b"S350".to_vec();
        page.extend_from_slice(&32u32.to_le_bytes());
        page.extend_from_slice(&(32u32 + body.len() as u32).to_le_bytes());
        page.extend_from_slice(&id.to_le_bytes());
        page.extend_from_slice(&9u16.to_le_bytes());
        page.extend_from_slice(b"SYNTH.ADV");
        page.resize(32, 0);
        page.extend_from_slice(body);
        let records: Vec<_> = names.iter().map(|&name| (name, page.as_slice())).collect();
        let path = self.0.join(format!("sampleS{suffix}.ALD"));
        fs::write(
            &path,
            support::fixture(suffix as u8 - b'A' + 1, &records, links, true),
        )
        .unwrap();
        path
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn cli(action: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_system35"));
    command.args(["sco", action]);
    command
}

fn success(output: Output) -> String {
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn failure(output: Output, message: &str) {
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains(message),
        "{output:?}"
    );
}

#[test]
fn text_reads_multiple_volumes_in_link_order_and_emits_page_offset_kind_and_raw() {
    let temp = Fixture::new();
    let links = [(1, 1), (2, 1)];
    let a = temp.archive('A', 0, b"\x82\xa0A", &[b"first.SCO"], &links);
    let b = temp.archive('B', 1, b"\x82\xa2R", &[b"second.SCO"], &links);
    let text = success(cli("text").arg(b).arg(a).output().unwrap());
    assert_eq!(
        text,
        "0\t00000020\ttext\t\"あ\"\t82a0\n1\t00000020\ttext\t\"い\"\t82a2\n"
    );
}

#[test]
fn disassembly_marks_commands_decoded_through_a_native_default_branch() {
    let temp = Fixture::new();
    let path = temp.archive('A', 0, b"ZT\x06\x41\x7fR", &[b"first.SCO"], &[(1, 1)]);
    let text = success(cli("disasm").arg(&path).output().unwrap());
    let lines: Vec<&str> = text.lines().skip(1).collect();
    assert_eq!(lines.len(), 2, "{text}");
    assert!(lines[0].contains("native-default"), "{text}");
    assert!(!lines[1].contains("native-default"), "{text}");
}

#[test]
fn disassembly_selects_names_and_links_and_displays_unread_zz0_bytes() {
    let temp = Fixture::new();
    let path = temp.archive(
        'A',
        0,
        b"ZZ\0\x40\x7f",
        &[b"first.SCO", b"second.SCO"],
        &[(1, 1), (1, 2)],
    );
    let text = success(
        cli("disasm")
            .arg(&path)
            .args(["--name", "second.SCO"])
            .output()
            .unwrap(),
    );
    assert_eq!(text.lines().count(), 2);
    assert!(text.contains("ZZ\\x00\t unread: 40 7f\t5a5a00407f"));
    let linked = success(
        cli("disasm")
            .arg(&path)
            .args(["--link", "1"])
            .output()
            .unwrap(),
    );
    assert_eq!(text, linked);
    failure(
        cli("disasm")
            .arg(&path)
            .args(["--name", "missing"])
            .output()
            .unwrap(),
        "no matching",
    );
    failure(
        cli("disasm")
            .arg(&path)
            .args(["--name", "first.SCO", "--link", "0"])
            .output()
            .unwrap(),
        "usage:",
    );
}

#[test]
fn display_code_page_changes_decoding_and_keeps_the_scenario_bytes() {
    let temp = Fixture::new();
    let path = temp.archive('A', 0, b"\x82\xa0A", &[b"first.SCO"], &[(1, 1)]);
    let sjis = success(cli("text").arg(&path).output().unwrap());
    let other = success(
        cli("text")
            .arg(&path)
            .args(["--encoding", "windows-1252"])
            .output()
            .unwrap(),
    );
    assert_ne!(sjis, other);
    assert!(sjis.ends_with("\t82a0\n"));
    assert!(other.ends_with("\t82a0\n"));
    failure(
        cli("text")
            .arg(&path)
            .args(["--encoding", "unknown-page"])
            .output()
            .unwrap(),
        "unknown display code page",
    );
}

#[test]
fn header_source_name_uses_the_selected_display_code_page() {
    let temp = Fixture::new();
    let path = temp.archive('A', 0, b"A", &[b"first.SCO"], &[(1, 1)]);
    let mut bytes = fs::read(&path).unwrap();
    let start = bytes.windows(4).position(|magic| magic == b"S350").unwrap();
    bytes[start + 16..start + 32].fill(0);
    bytes[start + 16..start + 18].copy_from_slice(&2u16.to_le_bytes());
    bytes[start + 18..start + 20].copy_from_slice(b"\x82\xa0");
    fs::write(&path, bytes).unwrap();
    let sjis = success(cli("disasm").arg(&path).output().unwrap());
    let other = success(
        cli("disasm")
            .arg(&path)
            .args(["--encoding", "windows-1252"])
            .output()
            .unwrap(),
    );
    assert!(sjis.contains("source=\"あ\""));
    assert!(other.contains("source=\"‚\u{a0}\""), "{other}");
    assert_eq!(
        sjis.lines().skip(1).collect::<Vec<_>>(),
        other.lines().skip(1).collect::<Vec<_>>()
    );
}

#[test]
fn disassembly_shows_reference_form_width_high_bit_and_raw_suffix() {
    let temp = Fixture::new();
    let path = temp.archive(
        'A',
        0,
        b"DR\x01\x55DR\xc0\x02\x00!\x03\x41\x7f!\xc0\x04\x40\x7fA",
        &[b"first.SCO"],
        &[(1, 1)],
    );
    let text = success(cli("disasm").arg(&path).output().unwrap());
    for form in [
        "R(v1,byte,high-bit=0,suffix=55)",
        "R(v2,word,high-bit=1,suffix=00)",
        "V(v3,byte,high-bit=0)",
        "V(v4,word,high-bit=1)",
    ] {
        assert!(text.contains(form), "missing {form}: {text}");
    }
}

#[test]
fn closed_stdout_exits_quietly_with_success() {
    let temp = Fixture::new();
    let path = temp.archive('A', 0, &vec![b'R'; 16384], &[b"first.SCO"], &[(1, 1)]);
    let mut child = cli("disasm")
        .arg(path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = child.stdout.take().unwrap();
    pipe.read_exact(&mut [0; 64]).unwrap();
    drop(pipe);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
}

#[test]
fn name_selection_keeps_exact_strict_shift_jis_matching() {
    let temp = Fixture::new();
    let path = temp.archive(
        'A',
        0,
        b"A",
        &[b"first.SCO", b"\x82\xa0.SCO"],
        &[(1, 1), (1, 2)],
    );
    for name in [" first.SCO", "first.SCO ", "FIRST.SCO", "‚\u{a0}.SCO"] {
        failure(
            cli("disasm")
                .arg(&path)
                .args(["--name", name, "--encoding", "windows-1252"])
                .output()
                .unwrap(),
            "no matching",
        );
    }
    success(
        cli("disasm")
            .arg(&path)
            .args(["--name", "あ.SCO", "--encoding", "windows-1252"])
            .output()
            .unwrap(),
    );
}

#[test]
fn malformed_pages_and_unknown_options_fail_with_context() {
    let temp = Fixture::new();
    let path = temp.archive('A', 9, b"!\x80", &[b"broken.SCO"], &[(1, 1)]);
    failure(
        cli("disasm").arg(&path).output().unwrap(),
        "ALD link 0: SCO page 9 at 0x00000022: truncated operand",
    );
    failure(
        cli("text")
            .arg(&path)
            .arg("--skip-errors")
            .output()
            .unwrap(),
        "unknown option",
    );
    failure(
        cli("disasm")
            .arg(&path)
            .args(["--link", "-1"])
            .output()
            .unwrap(),
        "nonnegative",
    );
    failure(
        cli("disasm").arg(&path).arg("--name").output().unwrap(),
        "requires a Unicode value",
    );
}

#[test]
fn selection_rejects_ambiguous_and_lossy_names() {
    let temp = Fixture::new();
    let path = temp.archive('A', 0, b"A", &[b"same.SCO", b"same.SCO"], &[(1, 1), (1, 2)]);
    failure(
        cli("disasm")
            .arg(&path)
            .args(["--name", "same.SCO"])
            .output()
            .unwrap(),
        "more than one matching",
    );
    success(
        cli("disasm")
            .arg(&path)
            .args(["--link", "1"])
            .output()
            .unwrap(),
    );
    let path = temp.archive('A', 0, b"A", &[b"\x81"], &[(1, 1)]);
    failure(
        cli("disasm")
            .arg(&path)
            .args(["--name", "�"])
            .output()
            .unwrap(),
        "no matching",
    );
}
