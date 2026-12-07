use std::ffi::OsString;
use std::fs::File;
use std::path::Path;

use system35_core::ald::{Archive, ArchiveSet, Error};

pub fn open_set(inputs: &[OsString]) -> crate::Result<ArchiveSet<File>> {
    let mut archives = Vec::new();
    let mut paths = Vec::new();
    let mut first_prefix: Option<(&Path, &[u8])> = None;
    for input in inputs {
        let path = Path::new(input);
        if !path
            .extension()
            .is_some_and(|extension| extension.as_encoded_bytes().eq_ignore_ascii_case(b"ald"))
        {
            return Err(format!("{}: expected an .ald file", path.display()).into());
        }
        let (letter, prefix) = path
            .file_stem()
            .and_then(|stem| stem.as_encoded_bytes().split_last())
            .filter(|(letter, _)| letter.is_ascii_alphabetic())
            .ok_or_else(|| {
                format!(
                    "{}: ALD filename must end in a volume letter before .ald",
                    path.display()
                )
            })?;
        if let Some((first_path, first)) = first_prefix {
            if !first.eq_ignore_ascii_case(prefix) {
                return Err(format!(
                    "mixed ALD prefixes: {} (prefix {}) and {} (prefix {})",
                    first_path.display(),
                    display_prefix(first),
                    path.display(),
                    display_prefix(prefix)
                )
                .into());
            }
        } else {
            first_prefix = Some((path, prefix));
        }
        let volume = letter.to_ascii_uppercase() - b'A' + 1;
        let file = File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
        let archive =
            Archive::open(file, volume).map_err(|error| format!("{}: {error}", path.display()))?;
        for diagnostic in archive.diagnostics() {
            eprintln!("{}: {diagnostic}", path.display());
        }
        archives.push(archive);
        paths.push((path, volume));
    }
    ArchiveSet::new(archives).map_err(|error| {
        let context = paths
            .iter()
            .filter(|(_, volume)| match &error {
                Error::DuplicateVolume(duplicate) => volume == duplicate,
                _ => true,
            })
            .map(|(path, volume)| format!("{} (volume {volume})", path.display()))
            .collect::<Vec<_>>()
            .join(", ");
        format!("{context}: {error}").into()
    })
}

fn display_prefix(prefix: &[u8]) -> String {
    std::str::from_utf8(prefix)
        .map(str::to_owned)
        .unwrap_or_else(|_| prefix.escape_ascii().to_string())
}

pub fn game_set(directory: &Path, resource: u8) -> crate::Result<ArchiveSet<File>> {
    optional_game_set(directory, resource)?.ok_or_else(|| {
        format!(
            "no {} ALD volumes found in the data directory",
            match resource {
                b'S' => "scenario",
                b'W' => "sound",
                _ => "graphics",
            }
        )
        .into()
    })
}

/// `<name><resource><volume>.ALD`, such as `GameSA.ALD` for scenario volume A.
pub fn is_volume(path: &Path, resource: u8) -> bool {
    if !path
        .extension()
        .is_some_and(|value| value.eq_ignore_ascii_case("ald"))
    {
        return false;
    }
    let Some(stem) = path.file_stem() else {
        return false;
    };
    let bytes = stem.as_encoded_bytes();
    bytes.len() >= 2
        && bytes[bytes.len() - 2].eq_ignore_ascii_case(&resource)
        && bytes[bytes.len() - 1].is_ascii_alphabetic()
}

pub fn optional_game_set(
    directory: &Path,
    resource: u8,
) -> crate::Result<Option<ArchiveSet<File>>> {
    let mut inputs = Vec::new();
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_file() && is_volume(&path, resource) {
            inputs.push(path.into_os_string());
        }
    }
    if inputs.is_empty() {
        return Ok(None);
    }
    inputs.sort();
    open_set(&inputs).map(Some)
}
