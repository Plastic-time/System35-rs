use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

use sha2::{Digest, Sha256};

#[path = "../../system35-core/tests/support/mod.rs"]
mod support;

struct Fixture(PathBuf);
impl Fixture {
    fn new(bodies: &[&[u8]]) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "system35-run-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        let pages: Vec<_> = bodies
            .iter()
            .enumerate()
            .map(|(id, body)| {
                let mut bytes = b"S350".to_vec();
                bytes.extend(32u32.to_le_bytes());
                bytes.extend((32 + body.len() as u32).to_le_bytes());
                bytes.extend((id as u32).to_le_bytes());
                bytes.resize(32, 0);
                bytes.extend(*body);
                bytes
            })
            .collect();
        let records: Vec<_> = pages
            .iter()
            .map(|page| (b"synthetic.SCO".as_slice(), page.as_slice()))
            .collect();
        let links: Vec<_> = (1..=records.len()).map(|index| (1, index as u16)).collect();
        fs::write(
            path.join("syntheticSA.ALD"),
            support::fixture(1, &records, &links, true),
        )
        .unwrap();
        Self(path)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn run(path: &Path, args: &[&str]) -> Output {
    Command::new(
        std::env::var_os("SYSTEM35_RUN_TEST_EXE")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_system35").into()),
    )
    .arg("run")
    .arg(path)
    .args(args)
    .output()
    .unwrap()
}

#[test]
fn run_starts_at_the_first_link_and_prints_executed_messages_with_a_trace() {
    let fixture = Fixture::new(&[b"%\x41\x7f\x82\xa0ZZ\0\x40\x7f", b"\x82\xa2%\x40\x7f"]);
    let output = run(&fixture.0, &["--trace"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, "い\nあ\n".as_bytes());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("trace\t0\t00000020\t%"), "{stderr}");
    assert!(stderr.contains("trace\t1\t00000020\tMESSAGE"), "{stderr}");
    assert!(
        stderr.contains("coverage: instructions=5 distinct-commands=2"),
        "{stderr}"
    );
}

#[test]
fn line_limit_stops_execution_and_the_display_code_page_is_a_caller_choice() {
    let fixture = Fixture::new(&[b"\x82\xa0R\x82\xa2ZZ\0\x40\x7f"]);
    let output = run(&fixture.0, &["--max-lines", "1"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, "あ\n".as_bytes());
    assert!(String::from_utf8_lossy(&output.stderr).contains("instructions=1 distinct-commands=0"));
    let output = run(&fixture.0, &["--max-lines", "0"]);
    assert!(output.status.success(), "{output:?}");
    assert!(output.stdout.is_empty());
    let output = run(
        &fixture.0,
        &["--max-lines", "1", "--encoding", "windows-1252"],
    );
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, "‚\u{a0}\n".as_bytes());
}

#[test]
fn unsupported_commands_and_silent_loops_fail_with_locations_and_coverage() {
    let fixture = Fixture::new(&[b"X\x41\x7fR"]);
    let output = run(&fixture.0, &[]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("VM page 0 at 0x00000020: unimplemented command X"),
        "{stderr}"
    );
    assert!(
        stderr.contains("coverage: X executed=1 stubbed=0 unimplemented=1"),
        "{stderr}"
    );
    let fixture = Fixture::new(&[b"@\x20\0\0\0"]);
    let output = run(&fixture.0, &["--step-limit", "2"]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("2 steps without a message or choice"),
        "{stderr}"
    );
    assert!(
        stderr.contains("instructions=2 distinct-commands=1"),
        "{stderr}"
    );
}

#[test]
fn real_jp_cd_startup_pins_the_first_literal_events_and_the_current_stop() {
    let Some(root) = std::env::var_os("SYSTEM35_SAMPLES") else {
        eprintln!("SKIP real VM regression: SYSTEM35_SAMPLES is not set");
        return;
    };
    let mut directories = vec![PathBuf::from(root)];
    let mut found = None;
    while let Some(directory) = directories.pop() {
        for entry in fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                directories.push(entry.path());
                continue;
            }
            let path = entry.path();
            if !path
                .file_name()
                .is_some_and(|name| name.as_encoded_bytes().ends_with(b"SA.ALD"))
            {
                continue;
            }
            let hash = format!("{:x}", Sha256::digest(fs::read(&path).unwrap()));
            if hash == "2fda9060fa41095086025009357c0df0c47674a5af8557acdc5ccfc88a059328" {
                found = Some(path.parent().unwrap().to_path_buf());
                break;
            }
        }
        if found.is_some() {
            break;
        }
    }
    let directory = found.expect("missing registered JP-CD scenario archive");
    let output = run(&directory, &["--max-lines", "8"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        output.stdout.iter().filter(|&&byte| byte == b'\n').count(),
        8
    );
    assert_eq!(
        format!("{:x}", Sha256::digest(&output.stdout)),
        "f4937c1e3f5bdc1e88a203bcea687ba607c7fb2ac89aeba089ce04182f1b578c"
    );
    let output = run(&directory, &[]);
    assert!(!output.status.success());
    assert_eq!(
        output.stdout.iter().filter(|&&byte| byte == b'\n').count(),
        54
    );
    assert_eq!(
        format!("{:x}", Sha256::digest(&output.stdout)),
        "81836546b9417286334b613a988143027a2e88b1fc20afb0aaecef09a541f7e2"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("VM page 33 at 0x0000099d: unimplemented command LP"),
        "{stderr}"
    );
    assert!(
        stderr.contains("instructions=47398 distinct-commands=34"),
        "{stderr}"
    );
    eprintln!("VM regression: JP-CD 8 limited / 54 literal events; current stop LP");
}
