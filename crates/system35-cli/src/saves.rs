use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use system35_core::vm::save::{Store, WriteMode};

pub struct Saves {
    directory: PathBuf,
    prefix: String,
}
impl Saves {
    pub fn new(
        files: &crate::files::GameFiles,
        override_directory: Option<&Path>,
    ) -> crate::Result<Self> {
        let name = files
            .names()
            .find(|n| crate::input::is_volume(Path::new(n), b'S'))
            .ok_or("no scenario save prefix")?;
        let stem = Path::new(name)
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or("invalid scenario save prefix")?;
        Ok(Self {
            directory: override_directory
                .map(Path::to_path_buf)
                .unwrap_or_else(|| files.save_directory()),
            prefix: stem[..stem.len() - 1].to_owned(),
        })
    }
    pub fn directory(&self) -> &Path {
        &self.directory
    }
    fn path(&self, slot: u16) -> io::Result<PathBuf> {
        if slot > 25 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let name = format!("{}{}.ASD", self.prefix, char::from(b'A' + slot as u8));
        // Windows filenames are case insensitive. Apply that rule on replay
        // hosts too, retaining an existing file's spelling.
        let mut matching = None;
        match fs::read_dir(&self.directory) {
            Ok(entries) => {
                for entry in entries {
                    let entry = entry?;
                    if entry
                        .file_name()
                        .to_string_lossy()
                        .eq_ignore_ascii_case(&name)
                    {
                        if matching.is_some() {
                            return Err(io::Error::other("conflicting save filenames"));
                        }
                        matching = Some(entry.path());
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        Ok(matching.unwrap_or_else(|| self.directory.join(name)))
    }
}
impl Store for Saves {
    fn read(&mut self, slot: u16) -> io::Result<Vec<u8>> {
        let file = File::open(self.path(slot)?)?;
        if file.metadata()?.len() > system35_core::asd::MAX_BYTES as u64 {
            return Err(io::Error::other("ASD exceeds the native save size limit"));
        }
        let mut bytes = Vec::new();
        file.take(system35_core::asd::MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > system35_core::asd::MAX_BYTES {
            return Err(io::Error::other("ASD exceeds the native save size limit"));
        }
        Ok(bytes)
    }
    fn write(&mut self, slot: u16, bytes: &[u8], mode: WriteMode) -> io::Result<()> {
        fs::create_dir_all(&self.directory)?;
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(mode == WriteMode::Replace)
            .open(self.path(slot)?)?;
        file.write_all(bytes)?;
        file.flush()
    }
    fn patch(&mut self, slot: u16, at: usize, bytes: &[u8]) -> io::Result<()> {
        let mut file = OpenOptions::new().write(true).open(self.path(slot)?)?;
        let at = at as u64;
        if bytes.is_empty() {
            return file.set_len(at);
        }
        file.seek(SeekFrom::Start(at))?;
        file.write_all(bytes)?;
        file.flush()
    }
    fn modified(&mut self, slot: u16) -> io::Result<[u16; 6]> {
        local_time(fs::metadata(self.path(slot)?)?.modified()?)
    }
}

fn local_time(time: std::time::SystemTime) -> io::Result<[u16; 6]> {
    #[cfg(all(windows, feature = "desktop"))]
    {
        system35_desktop::local_time(time).map_err(|e| io::Error::other(e.to_string()))
    }
    #[cfg(not(all(windows, feature = "desktop")))]
    {
        // Non-Windows tools have no platform local-time API. Use UTC there;
        // the player uses FileTimeToLocalFileTime, matching QT/LT.
        let seconds = time
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_secs();
        let days = (seconds / 86400) as i64 + 719468;
        let era = days / 146097;
        let doe = days - era * 146097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = mp + if mp < 10 { 3 } else { -9 };
        let year = y + i64::from(month <= 2);
        Ok([
            year as u16,
            month as u16,
            day as u16,
            (seconds / 3600 % 24) as u16,
            (seconds / 60 % 60) as u16,
            (seconds % 60) as u16,
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "system35-saves-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            fs::write(path.join("syntheticSA.ALD"), [0]).unwrap();
            fs::write(path.join("syntheticGA.ALD"), [0]).unwrap();
            Self(path)
        }
        fn saves(&self, override_directory: Option<&Path>) -> Saves {
            Saves::new(
                &crate::files::GameFiles::open(&self.0).unwrap(),
                override_directory,
            )
            .unwrap()
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    #[test]
    fn uses_the_scenario_prefix_and_native_tail_rules_without_touching_archives() {
        let fixture = Fixture::new();
        let mut saves = fixture.saves(None);
        assert_eq!(saves.directory(), fixture.0.canonicalize().unwrap());
        saves.write(0, &[1, 2, 3, 4], WriteMode::KeepTail).unwrap();
        assert!(fixture.0.join("syntheticSA.ASD").is_file());
        saves.write(0, &[5], WriteMode::KeepTail).unwrap();
        assert_eq!(saves.read(0).unwrap(), [5, 2, 3, 4]);
        saves.patch(0, 2, &[6]).unwrap();
        assert_eq!(saves.read(0).unwrap(), [5, 2, 6, 4]);
        saves.patch(0, 5, &[8]).unwrap();
        assert_eq!(saves.read(0).unwrap(), [5, 2, 6, 4, 0, 8]);
        saves.patch(0, 1, &[]).unwrap();
        assert_eq!(saves.read(0).unwrap(), [5]);
        saves.write(0, &[7], WriteMode::Replace).unwrap();
        assert_eq!(saves.read(0).unwrap(), [7]);
        assert!(saves.patch(1, 0, &[]).is_err());
        assert!(!fixture.0.join("syntheticSB.ASD").exists());
        let time = saves.modified(0).unwrap();
        assert!(time[0] >= 2026);
        assert!((1..=12).contains(&time[1]));
        assert_eq!(fs::read(fixture.0.join("syntheticSA.ALD")).unwrap(), [0]);
    }
    #[test]
    fn override_creates_its_directory_and_an_unwritable_location_returns_errors() {
        let fixture = Fixture::new();
        let destination = fixture.0.join("savedata");
        let mut saves = fixture.saves(Some(&destination));
        saves.write(25, &[9], WriteMode::KeepTail).unwrap();
        assert_eq!(fs::read(destination.join("syntheticSZ.ASD")).unwrap(), [9]);
        let blocker = fixture.0.join("blocker");
        fs::write(&blocker, []).unwrap();
        let mut saves = fixture.saves(Some(&blocker));
        assert!(saves.write(0, &[], WriteMode::KeepTail).is_err());
        assert!(saves.read(0).is_err());
        assert_eq!(fs::read(blocker).unwrap(), []);
    }
}
