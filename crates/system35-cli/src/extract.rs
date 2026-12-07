use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use encoding_rs::SHIFT_JIS;
use system35_core::ald::{ArchiveSet, Entry};

use crate::{Result, Selection};

pub fn extract<R: io::Read + io::Seek>(
    archives: &mut ArchiveSet<R>,
    output: &Path,
    selection: Option<Selection<'_>>,
) -> Result<()> {
    let selected = if let Some(Selection::Name(label)) = selection {
        let label = label.to_str().ok_or("--name must be Unicode")?;
        let mut matches = archives.entries().enumerate().filter(|(_, e)| {
            SHIFT_JIS
                .decode_without_bom_handling_and_without_replacement(e.raw_name())
                .is_some_and(|name| name == label)
        });
        let (index, _) = matches
            .next()
            .ok_or_else(|| format!("no entry named {label:?}"))?;
        if matches.next().is_some() {
            return Err(format!("more than one entry named {label:?}").into());
        }
        Some(index)
    } else if let Some(Selection::Link(link)) = selection {
        Some(
            archives
                .entries()
                .position(|entry| entry.link.index == link)
                .ok_or_else(|| format!("no entry at ALD link {link}"))?,
        )
    } else {
        None
    };
    if let Some(index) = selected {
        eprintln!(
            "selected ALD link {}",
            archives.entry(index).ok_or("entry disappeared")?.link.index
        );
    }
    let mut paths = BTreeMap::new();
    let files = archives
        .entries()
        .enumerate()
        .filter(|(index, _)| selected.is_none_or(|selection| selection == *index))
        .map(|(index, entry)| {
            let path = output_path(entry)?;
            check_path(&mut paths, &path)?;
            Ok((index, path))
        })
        .collect::<Result<Vec<_>>>()?;

    check_total_lengths(output, &files)?;
    let root_error = |error| {
        format!(
            "output root {} (completed files: 0): {error}",
            output.display()
        )
    };
    fs::create_dir_all(output).map_err(root_error)?;
    let root = output.canonicalize().map_err(root_error)?;
    check_total_lengths(&root, &files)?;
    check_existing(&root, &files)?;
    for (completed, (index, path)) in files.into_iter().enumerate() {
        let entry = archives.entry(index).ok_or("entry disappeared")?;
        let (name, _) = SHIFT_JIS.decode_without_bom_handling(entry.raw_name());
        let destination = root.join(&path);
        let context = format!(
            "ALD link {} ({name:?}) -> {} (completed files: {completed})",
            entry.link.index,
            destination.display()
        );
        let result = (|| -> Result<()> {
            if let Some(parent) = path.parent() {
                let mut current = root.clone();
                for component in parent.components() {
                    current.push(component);
                    match fs::create_dir(&current) {
                        Ok(()) => {}
                        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                            if !plain_directory(&fs::symlink_metadata(&current)?) {
                                return Err(format!(
                                    "unsafe output directory {}",
                                    current.display()
                                )
                                .into());
                            }
                        }
                        Err(error) => return Err(error.into()),
                    }
                }
            }
            let mut file = File::create_new(&destination)?;
            if let Err(error) = archives.write_entry(index, &mut file) {
                drop(file);
                fs::remove_file(&destination)
                    .map_err(|cleanup| format!("{error}; cannot remove partial file: {cleanup}"))?;
                return Err(error.into());
            }
            Ok(())
        })();
        if let Err(error) = result {
            return Err(format!("{context}: {error}").into());
        }
    }
    Ok(())
}

fn output_path(entry: Entry<'_>) -> Result<PathBuf> {
    let name = SHIFT_JIS
        .decode_without_bom_handling_and_without_replacement(entry.raw_name())
        .ok_or_else(|| {
            format!(
                "cannot decode entry name {}",
                entry.raw_name().escape_ascii()
            )
        })?;
    let mut path = PathBuf::new();
    for component in name.split(['/', '\\']) {
        if component.encode_utf16().count() > 255 {
            return Err(format!("entry path component exceeds 255 UTF-16 units: {name:?}").into());
        }
        if component.is_empty()
            || component.ends_with(['.', ' '])
            || component
                .chars()
                .any(|c| c.is_control() || "<>:\"|?*".contains(c))
            || device_name(component)
        {
            return Err(format!("unsafe entry path {name:?}").into());
        }
        path.push(component);
    }
    Ok(path)
}

fn device_name(component: &str) -> bool {
    let stem = component
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| {
            matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

fn check_path(paths: &mut BTreeMap<String, (PathBuf, bool)>, path: &Path) -> Result<()> {
    let mut original = PathBuf::new();
    let mut components = path.iter().peekable();
    while let Some(component) = components.next() {
        original.push(component);
        let key = original.to_string_lossy().to_uppercase();
        let directory = components.peek().is_some();
        if let Some((previous, was_directory)) = paths.insert(key, (original.clone(), directory))
            && (!was_directory || !directory || previous != original)
        {
            return Err(format!("output path collision at {}", path.display()).into());
        }
    }
    Ok(())
}

fn check_total_lengths(root: &Path, files: &[(usize, PathBuf)]) -> Result<()> {
    // Leave room for the Windows extended UNC prefix and terminating NUL.
    const MAX_PATH_UNITS: usize = 32_760;
    let absolute = std::path::absolute(root)?;
    for (_, path) in files {
        if absolute.join(path).to_string_lossy().encode_utf16().count() > MAX_PATH_UNITS {
            return Err(format!(
                "total output path exceeds {MAX_PATH_UNITS} UTF-16 units: {}",
                path.display()
            )
            .into());
        }
    }
    Ok(())
}

/// Check selected descendants of the caller's canonical output root.
fn check_existing(root: &Path, files: &[(usize, PathBuf)]) -> Result<()> {
    for (_, path) in files {
        let mut current = root.to_owned();
        let mut components = path.iter().peekable();
        while let Some(component) = components.next() {
            current.push(component);
            match fs::symlink_metadata(&current) {
                Ok(metadata) if components.peek().is_some() && plain_directory(&metadata) => {}
                Ok(_) => {
                    return Err(format!(
                        "output path already exists or is unsafe: {}",
                        current.display()
                    )
                    .into());
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
    Ok(())
}

fn plain_directory(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    metadata.file_type().is_dir()
}

#[cfg(test)]
#[path = "../../system35-core/tests/support/mod.rs"]
mod test_support;

#[cfg(test)]
mod tests {
    use super::*;
    use system35_core::ald::Archive;

    #[test]
    fn total_length_limit_includes_root_and_separator() {
        let root = Path::new("out");
        let prefix = std::path::absolute(root)
            .unwrap()
            .to_string_lossy()
            .encode_utf16()
            .count()
            + 1;
        let files = [(0, PathBuf::from("a".repeat(32_760 - prefix)))];
        assert!(check_total_lengths(root, &files).is_ok());
        let files = [(0, PathBuf::from("a".repeat(32_761 - prefix)))];
        assert!(check_total_lengths(root, &files).is_err());
    }

    #[test]
    fn removes_a_partial_destination_when_the_archive_shrinks() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("system35-partial-{}-{nonce}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let input = root.join("sampleA.ald");
        let bytes = super::test_support::fixture(
            1,
            &[(b"first", b"one"), (b"second", b"two")],
            &[(1, 1), (1, 2)],
            true,
        );
        fs::write(&input, bytes).unwrap();
        let archive = Archive::open(File::open(&input).unwrap(), 1).unwrap();
        let mut set = ArchiveSet::new(vec![archive]).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&input)
            .unwrap()
            .set_len(800)
            .unwrap();
        let output = root.join("out");
        let result = extract(&mut set, &output, None);
        let message = result.unwrap_err().to_string();
        assert!(message.contains("ALD link 1"), "{message}");
        assert!(message.contains("second"), "{message}");
        assert!(
            message.contains(&output.join("second").display().to_string()),
            "{message}"
        );
        assert!(message.contains("completed files: 1"), "{message}");
        assert_eq!(fs::read(output.join("first")).unwrap(), b"one");
        assert!(
            !output.join("second").exists(),
            "partial file was not removed"
        );
        drop(set);
        fs::remove_dir_all(root).unwrap();
    }
}
