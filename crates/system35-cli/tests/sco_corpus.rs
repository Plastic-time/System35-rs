use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use sha2::{Digest, Sha256};
use system35_core::ald::Archive;
use system35_core::sco::{InstructionKind, Page};

fn manifest(explicit: Option<&Path>, default: &Path) -> io::Result<String> {
    let mut text = include_str!("data/sco-hashes.txt").to_owned();
    match fs::read_to_string(explicit.unwrap_or(default)) {
        Ok(extra) => {
            text.push('\n');
            text.push_str(&extra);
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound && explicit.is_none() => {
            eprintln!("SKIP extra SCO regression: optional manifest is absent");
        }
        Err(error) => return Err(error),
    }
    Ok(text)
}

fn hash_file(path: &Path) -> String {
    let mut hash = Sha256::new();
    let mut file = File::open(path).unwrap();
    let mut chunk = [0; 65536];
    loop {
        let count = file.read(&mut chunk).unwrap();
        if count == 0 {
            break;
        }
        hash.update(&chunk[..count]);
    }
    format!("{:x}", hash.finalize())
}

fn scenario_archives(root: &Path, paths: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(root).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_dir() {
            scenario_archives(&entry.path(), paths);
        } else if entry
            .path()
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("ald"))
        {
            let path = entry.path();
            let stem = path.file_stem().unwrap().as_encoded_bytes();
            if stem.len() >= 2 && stem[stem.len() - 2].eq_ignore_ascii_case(&b'S') {
                paths.push(path);
            }
        }
    }
}

struct Temporary(PathBuf);
impl Temporary {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let path = std::env::temp_dir().join(format!(
                "system35-sco-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("{error}"),
            }
        }
    }
}
impl Drop for Temporary {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn cli_hash(path: &Path, command: &str, temp: &Temporary) -> String {
    let output = temp.0.join(command);
    let result = Command::new(env!("CARGO_BIN_EXE_system35"))
        .args(["sco", command])
        .arg(path)
        .stdout(Stdio::from(File::create(&output).unwrap()))
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    hash_file(&output)
}

#[test]
fn real_scenarios_roundtrip_every_byte_and_pin_counts_and_cli_disassembly() {
    let explicit = std::env::var_os("SYSTEM35_EXTRA_SCO_MANIFEST").map(PathBuf::from);
    let default = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/sco-hashes.txt");
    let text = manifest(explicit.as_deref(), &default).unwrap();
    let registered: Vec<_> = text
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .map(|line| line.split_whitespace().collect::<Vec<_>>())
        .collect();
    assert!(!registered.is_empty());
    assert!(
        registered.iter().all(|row| row.len() == 11),
        "SCO manifest requires 11 fields per row"
    );
    let Some(root) = std::env::var_os("SYSTEM35_SAMPLES") else {
        eprintln!("SKIP real SCO regression: SYSTEM35_SAMPLES is not set");
        return;
    };
    let mut paths = Vec::new();
    scenario_archives(Path::new(&root), &mut paths);
    paths.sort();
    let mut seen = BTreeSet::new();
    let mut mismatches = Vec::new();
    let temp = Temporary::new();
    for path in paths {
        let hash = hash_file(&path);
        let Some(expected) = registered.iter().find(|row| row[0] == hash) else {
            continue;
        };
        let slot = path
            .file_stem()
            .unwrap()
            .as_encoded_bytes()
            .last()
            .unwrap()
            .to_ascii_uppercase()
            - b'A'
            + 1;
        let mut archive = Archive::open(File::open(&path).unwrap(), slot).unwrap();
        let mut counts = [0usize; 6]; // pages, records, commands, message fragments, tables, data blocks
        let mut message_runs = 0usize;
        let entry_count = archive.entries().len();
        for index in 0..entry_count {
            let entry = archive.entry(index).unwrap();
            let link = entry.link.index;
            let mut bytes = Vec::new();
            archive.write_entry(index, &mut bytes).unwrap();
            let page = Page::decode(&bytes)
                .unwrap_or_else(|error| panic!("{hash}, ALD link {link}: {error}"));
            assert_eq!(page.header.page_id as usize, link);
            assert_eq!(
                page.encode().unwrap(),
                bytes,
                "roundtrip {hash} page {link}"
            );
            counts[0] += 1;
            let mut previous_message = None;
            let mut position = page.header.header_size as usize;
            for instruction in page.instructions.iter() {
                let instruction = instruction.unwrap();
                assert_eq!(instruction.offset as usize, position);
                position += instruction.raw.len();
                counts[1] += 1;
                match instruction.kind {
                    InstructionKind::Command { .. } => {
                        counts[2] += 1;
                        previous_message = None;
                    }
                    InstructionKind::Message { choice, .. } => {
                        counts[3] += 1;
                        if previous_message != Some(choice) {
                            message_runs += 1;
                        }
                        previous_message = Some(choice);
                    }
                    InstructionKind::DataTable { .. } => {
                        counts[4] += 1;
                        previous_message = None;
                    }
                    InstructionKind::Data { .. } => {
                        counts[5] += 1;
                        previous_message = None;
                    }
                }
            }
            assert_eq!(position, bytes.len());
        }
        let disasm = cli_hash(&path, "disasm", &temp);
        let messages = cli_hash(&path, "text", &temp);
        let actual = format!(
            "{hash} {} {} {} {} {} {} {disasm} {message_runs} {messages} pass",
            counts[0], counts[1], counts[2], counts[3], counts[4], counts[5]
        );
        eprintln!("SCO regression: {actual}");
        if actual.split_whitespace().collect::<Vec<_>>() != *expected {
            mismatches.push(actual);
        }
        seen.insert(hash);
    }
    for row in registered {
        assert!(
            seen.contains(row[0]),
            "missing registered SCO archive {}",
            row[0]
        );
    }
    assert!(
        mismatches.is_empty(),
        "SCO fingerprints differ: {mismatches:?}"
    );
    eprintln!(
        "SCO regression: {} archives passed byte-identical roundtrip",
        seen.len()
    );
}

#[test]
fn missing_explicit_sco_manifest_is_an_error_and_default_is_optional() {
    let temp = Temporary::new();
    let absent = temp.0.join("absent");
    assert!(manifest(None, &absent).is_ok());
    assert_eq!(
        manifest(Some(&absent), &absent).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    fs::write(&absent, "").unwrap();
    assert!(manifest(Some(&absent), &absent).is_ok());
}
