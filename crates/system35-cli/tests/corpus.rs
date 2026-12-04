use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use sha2::{Digest, Sha256};
use system35_core::ald::{Archive, ArchiveSet};

#[path = "../../system35-core/tests/support/mod.rs"]
mod support;

fn manifests() -> String {
    let explicit = std::env::var_os("SYSTEM35_EXTRA_MANIFEST").map(PathBuf::from);
    let default = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/ald-hashes.txt");
    manifests_from(explicit.as_deref(), &default).unwrap_or_else(|error| panic!("{error}"))
}

fn manifests_from(explicit: Option<&Path>, default: &Path) -> io::Result<String> {
    let mut manifest = include_str!("data/ald-hashes.txt").to_owned();
    let path = explicit.unwrap_or(default);
    match fs::read_to_string(path) {
        Ok(extra) => {
            manifest.push('\n');
            manifest.push_str(&extra);
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound && explicit.is_none() => {
            eprintln!("SKIP extra ALD regression: optional manifest is absent")
        }
        Err(error) => {
            return Err(io::Error::new(
                error.kind(),
                format!("cannot read extra ALD manifest {}: {error}", path.display()),
            ));
        }
    }
    Ok(manifest)
}

struct HashWriter(Sha256);
impl Write for HashWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn digest_file(path: &Path) -> String {
    let mut writer = HashWriter(Sha256::new());
    io::copy(&mut File::open(path).unwrap(), &mut writer).unwrap();
    format!("{:x}", writer.0.finalize())
}
fn files(dir: &Path, result: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_dir() {
            files(&entry.path(), result);
        } else if entry
            .path()
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("ald"))
        {
            result.push(entry.path());
        }
    }
}

fn entry_hashes(archive: &mut Archive<File>) -> String {
    let mut manifest = Sha256::new();
    let entry_count = archive.entries().len();
    for index in 0..entry_count {
        let entry = archive.entry(index).unwrap();
        manifest.update((entry.link.index as u32).to_le_bytes());
        manifest.update([entry.link.volume]);
        manifest.update(entry.link.entry_index.to_le_bytes());
        manifest.update(entry.header_offset.to_le_bytes());
        manifest.update(entry.header_size.to_le_bytes());
        manifest.update(entry.offset.to_le_bytes());
        manifest.update(entry.size.to_le_bytes());
        manifest.update(entry.timestamp.to_le_bytes());
        manifest.update((entry.raw_name().len() as u32).to_le_bytes());
        manifest.update(entry.raw_name());
        let mut payload = HashWriter(Sha256::new());
        archive.write_entry(index, &mut payload).unwrap();
        manifest.update(payload.0.finalize());
    }
    format!("{:x}", manifest.finalize())
}

#[derive(Debug, Default)]
struct Report {
    archives: usize,
    entries: usize,
    sets: usize,
}

fn check_corpus(
    paths: &[PathBuf],
    manifest: &str,
    expected_sets: &[(u8, usize)],
) -> Result<Report, String> {
    let mut report = Report::default();
    let registered: Vec<_> = manifest
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .map(|line| line.split_whitespace().collect::<Vec<_>>())
        .collect();
    let mut seen = BTreeSet::new();
    let mut groups = BTreeMap::<(PathBuf, u8), Vec<Archive<File>>>::new();
    for path in paths {
        let hash = digest_file(path);
        let expected = registered.iter().find(|fields| fields[0] == hash);
        let Some(expected) = expected else {
            eprintln!("SKIP unregistered ALD hash {hash}");
            continue;
        };
        let stem = path.file_stem().unwrap().as_encoded_bytes();
        let [.., resource, slot] = stem else {
            return Err(format!(
                "ALD filename has no resource/volume suffix: {}",
                path.display()
            ));
        };
        let resource = resource.to_ascii_uppercase();
        let volume = slot
            .to_ascii_uppercase()
            .checked_sub(b'A')
            .filter(|&index| index < 26)
            .map(|index| index + 1)
            .ok_or_else(|| format!("ALD filename has no volume letter: {}", path.display()))?;
        let mut archive = Archive::open(File::open(path).unwrap(), volume).unwrap();
        assert_eq!(
            archive.entries().len(),
            expected[1].parse::<usize>().unwrap(),
            "{hash}"
        );
        let mut diagnostics = Sha256::new();
        for diagnostic in archive.diagnostics() {
            diagnostics.update(diagnostic.to_string().as_bytes());
            diagnostics.update(b"\n");
        }
        let actual = format!("{:x}", diagnostics.finalize());
        let empty = format!("{:x}", Sha256::digest([]));
        assert_eq!(
            actual,
            *expected.get(3).unwrap_or(&empty.as_str()),
            "{hash}"
        );
        assert_eq!(entry_hashes(&mut archive), expected[2], "{hash}");
        report.archives += 1;
        report.entries += archive.entries().len();
        seen.insert(expected[0]);
        groups
            .entry((path.parent().unwrap().to_owned(), resource))
            .or_default()
            .push(archive);
    }
    let missing: Vec<_> = registered
        .iter()
        .filter(|fields| !seen.contains(fields[0]))
        .map(|fields| fields[0])
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "missing registered ALD hashes: {}",
            missing.join(", ")
        ));
    }
    for ((directory, resource), archives) in groups {
        let context = format!("{} ({})", directory.display(), char::from(resource));
        let set = ArchiveSet::new(archives).map_err(|error| format!("{context}: {error}"))?;
        let expected = expected_sets
            .iter()
            .find(|&&(prefix, _)| prefix == resource)
            .map(|&(_, count)| count)
            .ok_or_else(|| format!("{context}: no registered resource total"))?;
        let actual = set.entries().len();
        if actual != expected {
            return Err(format!(
                "{context}: expected {expected} entries, found {actual}"
            ));
        }
        report.sets += 1;
    }
    Ok(report)
}

#[test]
fn real_game_archives_match_registered_counts_metadata_and_every_payload_hash() {
    let manifest = manifests();
    let Some(root) = std::env::var_os("SYSTEM35_SAMPLES") else {
        eprintln!("SKIP real ALD regression: SYSTEM35_SAMPLES is not set");
        return;
    };
    let mut paths = Vec::new();
    files(Path::new(&root), &mut paths);
    paths.sort();
    assert!(!paths.is_empty(), "SYSTEM35_SAMPLES contains no ALD files");
    let report = check_corpus(&paths, &manifest, &[(b'G', 1222), (b'S', 201), (b'W', 51)]).unwrap();
    eprintln!(
        "real ALD regression: {} archives, {} sets, {} entry hashes passed",
        report.archives, report.sets, report.entries
    );
}

struct TestDir(PathBuf);
impl TestDir {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().canonicalize().unwrap();
        loop {
            let path = root.join(format!(
                "system35-corpus-{}-{}",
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

    fn archive(&self, name: &str, volume: u8, links: &[(u8, u16)]) -> (PathBuf, String) {
        let path = self.0.join(name);
        fs::write(
            &path,
            support::fixture(volume, &[(b"entry", b"payload")], links, true),
        )
        .unwrap();
        let mut archive = Archive::open(File::open(&path).unwrap(), volume).unwrap();
        let entry_count = archive.entries().len();
        let row = format!(
            "{} {} {}\n",
            digest_file(&path),
            entry_count,
            entry_hashes(&mut archive)
        );
        (path, row)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn corpus_rejects_a_directory_missing_a_registered_archive() {
    let dir = TestDir::new();
    let (a, first) = dir.archive("sampleGA.ald", 1, &[(1, 1)]);
    let (b, second) = dir.archive("sampleWA.ald", 1, &[(0, 0), (1, 1)]);
    fs::remove_file(b).unwrap();
    let error = check_corpus(&[a], &(first + &second), &[(b'G', 1)]).unwrap_err();
    assert!(error.contains("missing registered ALD hash"), "{error}");
}

#[test]
fn corpus_constructs_complete_volume_sets_with_link_holes() {
    let dir = TestDir::new();
    let links = [(1, 1), (0, 0), (2, 1)];
    let (a, first) = dir.archive("sampleGA.ald", 1, &links);
    let (b, second) = dir.archive("sampleGB.ald", 2, &links);
    let report = check_corpus(&[a, b], &(first + &second), &[(b'G', 2)]).unwrap();
    assert_eq!((report.archives, report.sets, report.entries), (2, 1, 2));
}

#[test]
fn corpus_rejects_a_missing_volume_in_a_registered_set() {
    let dir = TestDir::new();
    let (a, manifest) = dir.archive("sampleGA.ald", 1, &[(1, 1), (2, 1)]);
    let error = check_corpus(&[a], &manifest, &[(b'G', 2)]).unwrap_err();
    assert!(error.contains("needs missing volume 2"), "{error}");
}

#[test]
fn corpus_rejects_conflicting_links_between_registered_volumes() {
    let dir = TestDir::new();
    let (a, first) = dir.archive("sampleGA.ald", 1, &[(1, 1), (2, 1)]);
    let (b, second) = dir.archive("sampleGB.ald", 2, &[(1, 2), (2, 1)]);
    let error = check_corpus(&[a, b], &(first + &second), &[(b'G', 2)]).unwrap_err();
    assert!(error.contains("conflicting ALD link 0"), "{error}");
}

#[test]
fn corpus_rejects_an_incomplete_resource_total() {
    let dir = TestDir::new();
    let (a, manifest) = dir.archive("sampleGA.ald", 1, &[(1, 1)]);
    let error = check_corpus(&[a], &manifest, &[(b'G', 2)]).unwrap_err();
    assert!(error.contains("expected 2 entries, found 1"), "{error}");
}

#[test]
fn corpus_groups_volumes_by_both_directory_and_resource() {
    let first_dir = TestDir::new();
    let second_dir = TestDir::new();
    let (g, manifest) = first_dir.archive("sampleGA.ald", 1, &[(1, 1)]);
    let (s, _) = first_dir.archive("sampleSA.ald", 1, &[(1, 1)]);
    let (other_g, _) = second_dir.archive("sampleGA.ald", 1, &[(1, 1)]);
    let report = check_corpus(&[g, s, other_g], &manifest, &[(b'G', 1), (b'S', 1)]).unwrap();
    assert_eq!((report.archives, report.sets, report.entries), (3, 3, 3));
}

#[test]
fn explicit_missing_extra_manifest_fails_but_default_is_optional() {
    let dir = TestDir::new();
    let missing = dir.0.join("missing.txt");
    let error = manifests_from(Some(&missing), &missing).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::NotFound);
    assert!(error.to_string().contains(&missing.display().to_string()));
    assert_eq!(
        manifests_from(None, &missing).unwrap(),
        include_str!("data/ald-hashes.txt")
    );
    let empty = dir.0.join("empty.txt");
    fs::write(&empty, "").unwrap();
    assert!(manifests_from(Some(&empty), &missing).is_ok());
}
