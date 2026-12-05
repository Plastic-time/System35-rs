use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};

use system35_core::ald::Archive;
use system35_core::image;

const OFFSET: u64 = 0xcbf29ce484222325;

fn fingerprint(mut value: u64, bytes: &[u8]) -> u64 {
    for byte in bytes {
        value = (value ^ u64::from(*byte)).wrapping_mul(0x100000001b3);
    }
    value
}

fn files(path: &Path, result: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(path).unwrap() {
        let entry = entry.unwrap();
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            files(&entry.path(), result);
        } else if kind.is_file()
            && entry
                .path()
                .extension()
                .is_some_and(|value| value.eq_ignore_ascii_case("ald"))
            && [29_054_224, 19_082_256].contains(&entry.metadata().unwrap().len())
        {
            result.push(entry.path());
        }
    }
}

#[test]
fn japanese_sets_decode_every_shared_graphics_entry() {
    let Some(root) = std::env::var_os("SYSTEM35_SAMPLES") else {
        eprintln!("SKIP image corpus: SYSTEM35_SAMPLES is unset");
        return;
    };
    // FNV-1a identifies the two archives here without adding a core dependency.
    // The CLI archive regression independently checks their SHA-256 identities.
    let expected = [
        (
            0x91028ad85df3d527_u64,
            1,
            1048,
            86_991_848,
            0x860b7bb3fdbf685f_u64,
        ),
        (
            0xc3b4f5315c42f016_u64,
            2,
            174,
            33_843_448,
            0x18709a0e508db8e6_u64,
        ),
    ];
    let mut paths = Vec::new();
    files(Path::new(&root), &mut paths);
    let mut seen = BTreeSet::new();
    for path in paths {
        let mut file = File::open(path).unwrap();
        let mut raw_hash = OFFSET;
        let mut buffer = [0; 64 * 1024];
        loop {
            let length = file.read(&mut buffer).unwrap();
            if length == 0 {
                break;
            }
            raw_hash = fingerprint(raw_hash, &buffer[..length]);
        }
        let Some(&(_, volume, count, pixel_count, expected_hash)) =
            expected.iter().find(|row| row.0 == raw_hash)
        else {
            continue;
        };
        if !seen.insert(volume) {
            continue;
        }
        file.rewind().unwrap();
        let mut archive = Archive::open(file, volume).unwrap();
        assert_eq!(archive.entries().len(), count);
        let mut hash = OFFSET;
        let mut pixels = 0;
        let mut decoded = 0;
        let mut failed = Vec::new();
        for index in 0..count {
            let link = (archive.entry(index).unwrap().link.index + 1) as u32;
            let mut bytes = Vec::new();
            archive.write_entry(index, &mut bytes).unwrap();
            let image = match image::decode(&bytes) {
                Ok(image) => image,
                Err(error) => {
                    failed.push((link, error.to_string()));
                    continue;
                }
            };
            hash = fingerprint(hash, &link.to_le_bytes());
            hash = fingerprint(hash, &image.header.x.to_le_bytes());
            hash = fingerprint(hash, &image.header.y.to_le_bytes());
            hash = fingerprint(hash, &image.header.width.to_le_bytes());
            hash = fingerprint(hash, &image.header.height.to_le_bytes());
            hash = fingerprint(hash, &image.header.palette_mask.to_le_bytes());
            hash = fingerprint(hash, &image.pixels);
            for colour in image.palette {
                hash = fingerprint(hash, &[colour.red, colour.green, colour.blue]);
            }
            pixels += image.pixels.len();
            decoded += 1;
        }
        eprintln!(
            "JP-CD/JP-update G volume {volume}: decoded {decoded}, failed {}, pixels {pixels}",
            failed.len()
        );
        assert!(failed.is_empty(), "{failed:?}");
        assert_eq!(decoded, count);
        assert_eq!(pixels, pixel_count);
        assert_eq!(hash, expected_hash);
    }
    assert_eq!(
        seen,
        BTreeSet::from([1, 2]),
        "both Japanese graphics archives must be present"
    );
}
