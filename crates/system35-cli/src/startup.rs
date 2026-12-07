use std::fs;
use std::path::{Path, PathBuf};

/// Prefer the current game directory, then the directory beside the executable.
/// The distribution's data-track layout is recognized without walking a drive.
pub fn data_directory(current: &Path, executable: &Path) -> crate::Result<PathBuf> {
    let beside = executable
        .parent()
        .ok_or("executable has no parent directory")?;
    for base in [current, beside] {
        for path in [
            base.to_path_buf(),
            base.join("GAMEDATA"),
            base.join("data-track").join("GAMEDATA"),
        ] {
            if has_scenarios(&path)? {
                return Ok(path);
            }
        }
    }
    Err("no scenario ALD found; start in the game or free-distribution folder, or place this executable beside the game files".into())
}

fn has_scenarios(path: &Path) -> crate::Result<bool> {
    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(false);
        }
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let path = entry.path();
        if !path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("ald"))
        {
            continue;
        }
        let Some(stem) = path.file_stem().map(|stem| stem.as_encoded_bytes()) else {
            continue;
        };
        if stem.len() >= 2
            && stem[stem.len() - 2].eq_ignore_ascii_case(&b'S')
            && stem[stem.len() - 1].is_ascii_alphabetic()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct Directory(PathBuf);
    impl Directory {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "system35-startup-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn game(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("exampleSA.ALD"), []).unwrap();
            path
        }
    }
    impl Drop for Directory {
        fn drop(&mut self) {
            assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
            assert!(
                self.0
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("system35-startup-")
            );
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn starts_in_the_current_game_before_the_executable_directory() {
        let directory = Directory::new();
        let current = directory.game("current");
        let beside = directory.game("beside");
        assert_eq!(
            data_directory(&current, &beside.join("system35.exe")).unwrap(),
            current
        );
    }

    #[test]
    fn finds_data_beside_the_executable_or_in_the_distribution() {
        let directory = Directory::new();
        let beside = directory.game("beside");
        assert_eq!(
            data_directory(&directory.0, &beside.join("system35.exe")).unwrap(),
            beside
        );
        let data = directory.game("distribution/data-track/GAMEDATA");
        assert_eq!(
            data_directory(
                &directory.0.join("distribution"),
                &beside.join("system35.exe")
            )
            .unwrap(),
            data
        );
    }

    #[test]
    fn an_unrelated_archive_is_not_a_game() {
        let directory = Directory::new();
        fs::write(directory.0.join("exampleWA.ALD"), []).unwrap();
        assert!(data_directory(&directory.0, &directory.0.join("system35.exe")).is_err());
    }

    #[test]
    fn a_non_directory_candidate_does_not_hide_the_game_beside_the_executable() {
        let directory = Directory::new();
        fs::write(directory.0.join("GAMEDATA"), []).unwrap();
        let beside = directory.game("beside");
        assert_eq!(
            data_directory(&directory.0, &beside.join("system35.exe")).unwrap(),
            beside
        );
    }
}
