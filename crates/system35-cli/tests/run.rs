use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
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
    // Keep large audio/instruction traces out of anonymous pipes on Windows.
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let stderr = std::env::temp_dir().join(format!(
        "system35-run-stderr-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut output = Command::new(
        std::env::var_os("SYSTEM35_RUN_TEST_EXE")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_system35").into()),
    )
    .arg("run")
    .arg(path)
    .args(args)
    .stderr(fs::File::create_new(&stderr).unwrap())
    .output()
    .unwrap();
    output.stderr = fs::read(&stderr).unwrap();
    fs::remove_file(stderr).unwrap();
    output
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
    let fixture = Fixture::new(&[b"U\xffR"]);
    let output = run(&fixture.0, &[]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("VM page 0 at 0x00000020: unimplemented command U\\xff"),
        "{stderr}"
    );
    assert!(
        stderr.contains("coverage: U\\xff executed=1 stubbed=0 unimplemented=1"),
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
fn scripted_choices_print_labels_and_take_only_the_selected_target() {
    let fixture =
        Fixture::new(&[b"$\x31\0\0\0\x82\xa0$$\x36\0\0\0\x82\xa2$]\x82\xa4ZZ\0\x82\xa6ZZ\0"]);
    let output = run(&fixture.0, &["--choices", "2", "--trace"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, "[1] あ\n[2] い\nえ\n".as_bytes());
    assert!(String::from_utf8_lossy(&output.stderr).contains("choices=1 seed=1 clock-baseline=0"));
    let output = run(&fixture.0, &["--choices", "3"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("invalid choice number 3"));
    let output = run(&fixture.0, &[]);
    assert_eq!(output.status.code(), Some(4));
    assert_eq!(output.stdout, "[1] あ\n[2] い\n".as_bytes());
    assert!(String::from_utf8_lossy(&output.stderr).contains("end of choice input"));
}

#[test]
fn offscreen_output_stays_in_trace_and_seed_and_clock_are_reported() {
    let fixture =
        Fixture::new(&[b"T\x02\x80\x7f\x40\x7f\x82\xa0T\x50\x7f\x01\x2c\x7f\x82\xa2ZZ\0"]);
    let output = run(
        &fixture.0,
        &["--trace", "--seed", "4294967295", "--clock-baseline", "123"],
    );
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, "い\n".as_bytes());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("draw\t0\t00000026\twindow=0\tx=640\ty=0\tあ"),
        "{stderr}"
    );
    assert!(stderr.contains("messages=1 draws=1 choices=0 seed=4294967295 clock-baseline=123"));
}

#[test]
fn desktop_answer_is_portable_and_can_reproduce_a_recorded_environment() {
    let fixture = Fixture::new(&[b"ZZ\x03\x81\x7fH\0\x81\x7fRH\0\x82\x7fRH\0\x83\x7fZZ\0"]);
    let output = Command::new(env!("CARGO_BIN_EXE_system35"))
        .arg("run")
        .arg(&fixture.0)
        .env("PATH", "")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, "６４０\n４８０\n３２\n".as_bytes());
    let output = run(&fixture.0, &["--desktop", "1920,1080,32"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, "１９２０\n１０８０\n３２\n".as_bytes());
    for value in ["0,480,32", "640,480", "640,480,32,1", "a,480,32"] {
        assert!(!run(&fixture.0, &["--desktop", value]).status.success());
    }
    let output = run(
        &fixture.0,
        &["--desktop", "800,600,32", "--desktop", "640,480,8"],
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("repeated --desktop"));
}

#[test]
fn pointer_input_is_supplied_by_the_caller_and_reused_on_a_second_visit() {
    let fixture =
        Fixture::new(&[b"IM\x81\x7f\x82\x7fH\0\x81\x7fRH\0\x82\x7fRH\0\x80\x7fR@\x20\0\0\0"]);
    let input = fixture.0.join("pointer.txt");
    fs::write(&input, "# page:offset x,y,buttons\n0:0x20 17,23,32\n").unwrap();
    let output = run(
        &fixture.0,
        &["--input", input.to_str().unwrap(), "--max-lines", "6"],
    );
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        output.stdout,
        "１７\n２３\n３２\n１７\n２３\n３２\n".as_bytes()
    );
    let output = run(&fixture.0, &[]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains(
        "host unavailable: pointer input; add a line \"0:0x20 x,y,buttons\" to an --input file"
    ));
    fs::write(&input, "\u{feff}0:0x20 17,23,32\r\n").unwrap();
    let output = run(
        &fixture.0,
        &["--input", input.to_str().unwrap(), "--max-lines", "3"],
    );
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, "１７\n２３\n３２\n".as_bytes());
    let output = run(
        &fixture.0,
        &[
            "--input",
            input.to_str().unwrap(),
            "--input",
            input.to_str().unwrap(),
        ],
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("repeated --input"));
    for source in [
        "0:0x20 1,2",
        "0:bad 1,2,3",
        "0:20 1,2,3",
        "0:0x20 1,2,3\n0:0x20 4,5,6",
        "0:0x20 1,2,3 trailing",
    ] {
        fs::write(&input, source).unwrap();
        // A file that parses would run with no lines and succeed.
        assert!(
            !run(
                &fixture.0,
                &["--input", input.to_str().unwrap(), "--max-lines", "0"]
            )
            .status
            .success(),
            "{source:?}"
        );
    }
}

#[test]
fn timer_measurements_can_be_host_answers_independent_of_instruction_cost() {
    // ZT1 starts the timer 50 ms in the past, so the clock answer is nonzero.
    let fixture = Fixture::new(&[b"ZT\x01\x72\x7fZT\x05\x8a\x7fH\0\x8a\x7fZZ\0"]);
    let input = fixture.0.join("timer.txt");
    fs::write(&input, "0:0x25 timer=1\n").unwrap();
    let output = run(&fixture.0, &["--input", input.to_str().unwrap()]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, "１\n".as_bytes());
    let output = run(&fixture.0, &[]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, "５\n".as_bytes());
}

#[test]
fn interactive_choices_retry_bad_input_and_support_explicit_cancel() {
    let fixture =
        Fixture::new(&[b"$\x31\0\0\0\x82\xa0$$\x36\0\0\0\x82\xa2$]\x82\xa4ZZ\0\x82\xa6ZZ\0"]);
    let mut child = Command::new(env!("CARGO_BIN_EXE_system35"))
        .arg("run")
        .arg(&fixture.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"9\n0\nabc\n2\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, "[1] あ\n[2] い\nえ\n".as_bytes());
    assert_eq!(
        String::from_utf8_lossy(&output.stderr)
            .matches("invalid choice input")
            .count(),
        3
    );
    let output = run(&fixture.0, &["--choices", "cancel"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, "[1] あ\n[2] い\nう\n".as_bytes());
}

#[test]
fn choice_eof_and_answer_exhaustion_have_distinct_exit_codes() {
    let fixture = Fixture::new(&[b"$\x20\0\0\0$]"]);
    assert_eq!(run(&fixture.0, &[]).status.code(), Some(4));
    assert_eq!(run(&fixture.0, &["--choices", "1"]).status.code(), Some(3));
    assert_eq!(run(&Fixture::new(&[b"ZZ\0"]).0, &[]).status.code(), Some(0));
}

#[test]
fn key_waits_answer_confirm_and_polls_answer_no_keys() {
    let fixture = Fixture::new(&[b"IK\0H\0\x80\x7fRIK\x01H\0\x80\x7fRIK\x02H\0\x80\x7fRIK\x03H\0\x80\x7fRIK\x06H\0\x80\x7fZZ\0"]);
    let output = run(&fixture.0, &[]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, "１６\n１６\n０\n０\n０\n".as_bytes());
}

#[test]
fn text_inside_the_viewport_but_outside_the_message_region_stays_in_trace() {
    let fixture = Fixture::new(&[b"T\x40\x7f\x40\x7f\x82\xa0ZZ\0"]);
    let output = run(&fixture.0, &["--trace"]);
    assert!(output.status.success(), "{output:?}");
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("draw\t0\t00000025\twindow=0\tx=0\ty=0\tあ")
    );
}

#[test]
fn both_japanese_sets_pin_messages_first_choice_and_a_fixed_choice_path() {
    let Some(root) = std::env::var_os("SYSTEM35_SAMPLES") else {
        eprintln!("SKIP real VM regression: SYSTEM35_SAMPLES is not set");
        return;
    };
    let hashes = [
        "2fda9060fa41095086025009357c0df0c47674a5af8557acdc5ccfc88a059328",
        "6803ff7b17b1a06850f33f8ee5eff7b3b6f774fcd18293b6f3308addc4a668b7",
    ];
    let mut directories = vec![PathBuf::from(root)];
    let mut found = [None, None];
    while let Some(directory) = directories.pop() {
        for entry in fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                directories.push(entry.path());
                continue;
            }
            let path = entry.path();
            if !path
                .file_stem()
                .is_some_and(|name| name.as_encoded_bytes().ends_with(b"SA"))
            {
                continue;
            }
            let hash = format!("{:x}", Sha256::digest(fs::read(&path).unwrap()));
            if let Some(index) = hashes.iter().position(|&expected| expected == hash) {
                found[index] = Some(path.parent().unwrap().to_path_buf());
            }
        }
    }
    for (index, directory) in found.into_iter().enumerate() {
        let directory = directory.expect("missing registered Japanese scenario archive");
        for (args, lines, messages, instructions, choices, hash) in [
            (
                vec![],
                226,
                221,
                57435,
                1,
                "1e58c1ab9658535e1616db642cad212f1f64bd1698da6db9b90b295ccc710f45",
            ),
            (
                vec!["--choices", "5"],
                245,
                235,
                58619,
                2,
                "2ef02ebb282778cd2eaa13c71edc8b3a5d82d33056f66b53ae8fbc98f954c39c",
            ),
        ] {
            let input =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kichikuou-input.txt");
            let mut args = args;
            args.extend(["--input", input.to_str().unwrap(), "--trace"]);
            let output = run(&directory, &args);
            let stderr = String::from_utf8_lossy(&output.stderr);
            let summary: Vec<_> = stderr
                .lines()
                .filter(|line| !line.starts_with("trace\t"))
                .collect();
            assert_eq!(
                output.status.code(),
                Some(if choices == 1 { 4 } else { 3 }),
                "{summary:?}"
            );
            assert_eq!(
                output.stdout.iter().filter(|&&byte| byte == b'\n').count(),
                lines
            );
            assert_eq!(format!("{:x}", Sha256::digest(&output.stdout)), hash);
            assert!(stderr.contains(&format!("instructions={instructions} distinct-commands=60 messages={messages} draws=63 choices={choices} seed=1 clock-baseline=0")),"{summary:?}");
            let partial_writes = choices * 2;
            assert_eq!(
                stderr
                    .lines()
                    .filter(|line| line.starts_with("trace\t") && line.ends_with("\tQP"))
                    .count(),
                partial_writes,
                "{summary:?}"
            );
            assert!(!stderr.contains("coverage: QP "), "QP is fully implemented");
            assert!(!stderr.contains("unimplemented=1"));
            // Off-screen draws include the benchmark labels fed by the timer answers.
            let draws: String = stderr
                .lines()
                .filter(|line| line.starts_with("draw\t"))
                .map(|line| format!("{line}\n"))
                .collect();
            assert_eq!(
                format!("{:x}", Sha256::digest(draws.as_bytes())),
                "9e54c349b27f824f38704730cf2d97a40e080523b761767ed847746402efd6b8"
            );
        }
        eprintln!(
            "VM regression set {index}: 221 messages to first choice; 235 messages with --choices 5"
        );
    }
}
