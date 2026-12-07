//! One read-only owner for loose game files and a disc's data track.

use encoding_rs::{GBK, SHIFT_JIS};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use system35_core::audio::cue::TrackMode;
use system35_core::iso9660::{FileReader, Image, Layout, NameEncoding, SectorReader};

use crate::Result;

#[derive(Debug)]
enum Location {
    Folder(PathBuf),
    Disc {
        image: PathBuf,
        layout: Layout,
        offset: u64,
        length: u64,
    },
}
#[derive(Debug)]
struct Entry {
    name: OsString,
    location: Location,
}

pub enum GameFile {
    Folder(File),
    Disc(FileReader<SectorReader<File>>),
}
impl GameFile {
    pub fn from_folder(path: &Path) -> io::Result<Self> {
        File::open(path).map(Self::Folder)
    }
}
impl Read for GameFile {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Folder(file) => file.read(bytes),
            Self::Disc(file) => file.read(bytes),
        }
    }
}
impl Seek for GameFile {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        match self {
            Self::Folder(file) => file.seek(from),
            Self::Disc(file) => file.seek(from),
        }
    }
}

#[derive(Debug)]
pub struct GameFiles {
    entries: Vec<Entry>,
    directory: PathBuf,
    cue: Option<PathBuf>,
}
impl GameFiles {
    /// A complete loose layout wins. A partial patch folder is merged with
    /// a sibling CUE; without a CUE, a scenario-only folder still serves run.
    pub fn open(path: &Path) -> Result<Self> {
        let path = path.canonicalize()?;
        if path.is_file() {
            if !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("cue"))
            {
                return Err("expected a game directory or .cue sheet".into());
            }
            return Self::disc(&path);
        }
        let mut partial = None;
        for directory in [&path, &path.join("GAMEDATA")] {
            if let Ok(entries) = folder_entries(directory) {
                let files = Self {
                    entries,
                    directory: directory.clone(),
                    cue: None,
                };
                if files.has(b'S') {
                    files.check_names()?;
                    if files.has(b'G') {
                        let mut files = files;
                        if *directory != path {
                            // An update beside a complete GAMEDATA replaces its file.
                            files.apply_overrides(std::slice::from_ref(&path))?;
                        }
                        return Ok(files);
                    }
                    if partial.is_none() {
                        partial = Some(files);
                    }
                }
            }
        }
        let mut error = None;
        for entry in sorted_entries(&path)? {
            let file = entry.path();
            if entry.file_type()?.is_file()
                && file
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("cue"))
            {
                match Self::disc(&file) {
                    Ok(files) if files.has(b'S') => return Ok(files),
                    Ok(_) => {}
                    Err(e) => error = Some(e),
                }
            }
        }
        if let Some(files) = partial {
            return Ok(files);
        }
        Err(error.unwrap_or_else(|| "no scenario ALD found; put System35-rs.exe beside the game files, GAMEDATA, or a CUE and its image".into()))
    }

    fn disc(cue: &Path) -> Result<Self> {
        let sheet = system35_host::music::read_cue(cue)?;
        let directory = cue.parent().ok_or("cue has no directory")?.canonicalize()?;
        let mut candidates = Vec::new();
        for track in sheet
            .tracks
            .iter()
            .filter(|t| matches!(t.mode, TrackMode::Mode1Raw | TrackMode::Mode1Cooked))
        {
            let image = directory
                .join(&sheet.files[track.file_index])
                .canonicalize()?;
            if !image.starts_with(&directory) {
                return Err("cue data image leaves its directory".into());
            }
            let file = File::open(&image)?;
            let layout = Layout::from_cue(&sheet, track.number, file.metadata()?.len())?;
            let parsed = Image::read(&mut SectorReader::new(file, layout)?)?;
            let gamedata = parsed.entries.iter().any(|e| {
                e.directory && e.parent.is_none() && e.name.eq_ignore_ascii_case(b"GAMEDATA")
            });
            let mut entries = Vec::new();
            for (index, entry) in parsed.entries.iter().enumerate() {
                if entry.directory {
                    continue;
                }
                let components: Vec<_> = parsed
                    .path(index)
                    .into_iter()
                    .map(|c| decode_name(c, parsed.encoding))
                    .collect::<Result<_>>()?;
                let name = match components.as_slice() {
                    [name] if !gamedata => name,
                    [folder, name] if gamedata && folder.eq_ignore_ascii_case("GAMEDATA") => name,
                    _ => continue,
                };
                entries.push(Entry {
                    name: name.into(),
                    location: Location::Disc {
                        image: image.clone(),
                        layout,
                        offset: entry.offset,
                        length: entry.length,
                    },
                });
            }
            let files = Self {
                entries,
                directory: directory.clone(),
                cue: Some(cue.to_owned()),
            };
            if files.has(b'S') {
                candidates.push(files);
            }
        }
        if candidates.len() != 1 {
            return Err("cue must contain exactly one data track with game files".into());
        }
        let mut files = candidates.pop().ok_or("no game data track")?;
        files.check_names()?;
        files.apply_overrides(&[directory.clone(), directory.join("GAMEDATA")])?;
        Ok(files)
    }

    /// Replace game files by same-named files in `layers`, nearest first: a
    /// file beside the executable beats `GAMEDATA`, which beats the base set.
    /// Contents, rather than timestamps, select the update, just as replacing
    /// a loose file would.
    fn apply_overrides(&mut self, layers: &[PathBuf]) -> Result<()> {
        let mut replaced = vec![false; self.entries.len()];
        for layer in layers {
            let entries = match folder_entries(layer) {
                Ok(entries) => entries,
                Err(_) if !layer.exists() => continue,
                Err(e) => return Err(e),
            };
            for (existing, replaced) in self.entries.iter_mut().zip(&mut replaced) {
                if *replaced {
                    continue;
                }
                let name = existing.name.to_str().ok_or("non-Unicode game file name")?;
                let alias = patch_alias(name);
                let matches: Vec<_> = entries
                    .iter()
                    .filter(|entry| {
                        entry.name.to_str().is_some_and(|n| {
                            n.eq_ignore_ascii_case(name)
                                || alias.as_ref().is_some_and(|a| n.eq_ignore_ascii_case(a))
                        })
                    })
                    .collect();
                if matches.len() > 1 {
                    return Err(
                        format!("conflicting overrides for {name} in {}", layer.display()).into(),
                    );
                }
                if let Some(entry) = matches.first() {
                    let Location::Folder(path) = &entry.location else {
                        unreachable!()
                    };
                    existing.location = Location::Folder(path.clone());
                    *replaced = true;
                }
            }
        }
        Ok(())
    }

    fn check_names(&self) -> Result<()> {
        let mut names = std::collections::BTreeSet::new();
        for entry in &self.entries {
            if !names.insert(entry.name.to_string_lossy().to_ascii_lowercase()) {
                return Err(
                    format!("duplicate game file name: {}", entry.name.to_string_lossy()).into(),
                );
            }
        }
        Ok(())
    }
    pub fn has(&self, resource: u8) -> bool {
        self.names()
            .any(|n| crate::input::is_volume(Path::new(n), resource))
    }
    pub fn names(&self) -> impl Iterator<Item = &OsStr> {
        self.entries.iter().map(|e| e.name.as_os_str())
    }
    pub fn directory(&self) -> &Path {
        &self.directory
    }
    #[cfg(any(feature = "desktop", test))]
    pub fn save_directory(&self) -> PathBuf {
        if self.cue.is_some() {
            self.directory.join("savedata")
        } else {
            self.directory.clone()
        }
    }
    pub fn music(&self) -> Option<&Path> {
        self.cue.as_deref()
    }
    pub fn open_file(&self, name: &OsStr) -> Result<GameFile> {
        let entry = self
            .entries
            .iter()
            .find(|e| e.name == name)
            .ok_or("game file not found")?;
        match &entry.location {
            Location::Folder(path) => Ok(GameFile::from_folder(path)?),
            Location::Disc {
                image,
                layout,
                offset,
                length,
            } => Ok(GameFile::Disc(FileReader::new(
                SectorReader::new(File::open(image)?, *layout)?,
                *offset,
                *length,
            )?)),
        }
    }
    #[cfg(feature = "desktop")]
    pub fn runtime_assets(
        &self,
        override_path: Option<&Path>,
    ) -> Result<system35_host::runtime::Assets> {
        let read = |file: GameFile| -> Result<system35_host::runtime::Assets> {
            let mut bytes = Vec::new();
            file.take(274433).read_to_end(&mut bytes)?;
            system35_host::runtime::assets(&bytes).map_err(|_| "expected Japanese System 3.5 runtime (SHA-256 ac99fbcd47ae1ad1f8a6d16f55e76d8ca903ecc20f6172ddb7058b3822b01811)".into())
        };
        if let Some(path) = override_path {
            return read(GameFile::Folder(File::open(path)?));
        }
        if let Some(name) = self
            .names()
            .find(|n| n.eq_ignore_ascii_case("SYSTEM35.EXE"))
            && let Ok(marker) = self.open_file(name).and_then(&read)
        {
            return Ok(marker);
        }
        // Some installations keep the matching runtime above their ALDs;
        // a different build beside the ALDs must not hide it.
        if self.cue.is_none()
            && let Some(parent) = self.directory.parent()
            && let Ok(file) = File::open(parent.join("SYSTEM35.EXE"))
            && let Ok(marker) = read(GameFile::Folder(file))
        {
            return Ok(marker);
        }
        Err("no matching Japanese System 3.5 runtime found; use --runtime <SYSTEM35.EXE>".into())
    }
}

fn sorted_entries(path: &Path) -> Result<Vec<fs::DirEntry>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(path)? {
        if entries.len() >= 2048 {
            return Err("game directory has more than 2048 entries".into());
        }
        entries.push(entry?);
    }
    entries.sort_by_key(|e| {
        (
            e.file_name().to_string_lossy().to_ascii_lowercase(),
            e.file_name(),
        )
    });
    Ok(entries)
}
fn folder_entries(path: &Path) -> Result<Vec<Entry>> {
    sorted_entries(path)?
        .into_iter()
        .filter_map(|e| match e.file_type() {
            Ok(kind) if kind.is_file() => Some(Ok(Entry {
                name: e.file_name(),
                location: Location::Folder(e.path()),
            })),
            Ok(_) => None,
            Err(e) => Some(Err(e.into())),
        })
        .collect()
}
fn decode_name(bytes: &[u8], encoding: NameEncoding) -> Result<String> {
    let name = match encoding {
        NameEncoding::Joliet => std::str::from_utf8(bytes)?.to_owned(),
        NameEncoding::Primary => SHIFT_JIS
            .decode_without_bom_handling_and_without_replacement(bytes)
            .ok_or("ISO primary identifier is not Shift-JIS")?
            .into_owned(),
    };
    if name.contains(['/', '\\', ':', '\0']) || name == "." || name == ".." {
        return Err("unsafe ISO game filename".into());
    }
    Ok(name)
}
/// Some ANSI LZH extractors decode the original Shift-JIS name as CP936.
/// Only a lossless round trip of that complete name is an alias.
fn patch_alias(name: &str) -> Option<String> {
    let (raw, _, bad) = SHIFT_JIS.encode(name);
    if bad {
        return None;
    }
    let alias = GBK.decode_without_bom_handling_and_without_replacement(&raw)?;
    let (round_trip, _, bad) = GBK.encode(&alias);
    (!bad && round_trip == raw && alias != name).then(|| alias.into_owned())
}

#[cfg(test)]
#[path = "../../system35-core/tests/support/iso.rs"]
mod iso_fixture;

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::sync::atomic::{AtomicU64, Ordering};

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "system35-files-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn disc(&self, name: &[u8], joliet: bool, raw: bool) -> PathBuf {
            let image = iso_fixture::image(
                &[
                    (name, b"scenario"),
                    (&iso_fixture::name("SYSTEM35.EXE;1", joliet), b"runtime"),
                ],
                joliet,
            );
            fs::write(
                self.0.join("DISC.img"),
                if raw {
                    iso_fixture::raw(&image, 0, 0)
                } else {
                    image
                },
            )
            .unwrap();
            let cue = self.0.join("DISC.cue");
            fs::write(
                &cue,
                format!(
                    "FILE DISC.img BINARY\nTRACK 1 MODE1/{}\nINDEX 1 00:00:00\n",
                    if raw { 2352 } else { 2048 }
                ),
            )
            .unwrap();
            cue
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
            assert!(
                self.0
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("system35-files-")
            );
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    fn bytes(files: &GameFiles, name: &str) -> Vec<u8> {
        let mut bytes = Vec::new();
        files
            .open_file(OsStr::new(name))
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        bytes
    }
    #[test]
    fn folder_and_raw_or_cooked_disc_share_one_seekable_game_file_source() {
        for raw in [false, true] {
            for joliet in [false, true] {
                let temp = Temp::new();
                let cue = temp.disc(&iso_fixture::name("TESTSA.ALD;1", joliet), joliet, raw);
                let files = GameFiles::open(&temp.0).unwrap();
                assert_eq!(bytes(&files, "TESTSA.ALD"), b"scenario");
                assert_eq!(files.music().unwrap(), cue.canonicalize().unwrap());
                assert!(files.has(b'S'));
                assert!(!files.has(b'G'));
                assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 2);
                fs::create_dir(temp.0.join("GAMEDATA")).unwrap();
                fs::write(temp.0.join("GAMEDATA/TESTSA.ALD"), b"new scenario").unwrap();
                fs::write(temp.0.join("GAMEDATA/TESTGA.ALD"), b"graphics").unwrap();
                let folder = GameFiles::open(&temp.0).unwrap();
                assert_eq!(bytes(&folder, "TESTSA.ALD"), b"new scenario");
                assert_eq!(
                    bytes(&GameFiles::open(&cue).unwrap(), "TESTSA.ALD"),
                    b"new scenario"
                );
                assert!(folder.music().is_none());
            }
        }
    }
    #[test]
    fn a_patch_is_a_complete_name_or_its_lossless_cp936_alias_not_a_suffix() {
        let temp = Temp::new();
        let cue = temp.disc(&iso_fixture::name("鬼畜王SA.ALD;1", true), true, true);
        assert_eq!(patch_alias("鬼畜王SA.ALD").unwrap(), "婼抺墹SA.ALD");
        fs::write(temp.0.join("anotherSA.ALD"), b"unrelated").unwrap();
        assert_eq!(
            bytes(&GameFiles::open(&cue).unwrap(), "鬼畜王SA.ALD"),
            b"scenario"
        );
        fs::write(temp.0.join("婼抺墹SA.ald"), b"update").unwrap();
        assert_eq!(
            bytes(&GameFiles::open(&temp.0).unwrap(), "鬼畜王SA.ALD"),
            b"update"
        );
        fs::write(temp.0.join("鬼畜王SA.ALD"), b"conflict").unwrap();
        assert!(
            GameFiles::open(&cue)
                .unwrap_err()
                .to_string()
                .contains("conflicting overrides")
        );
    }
    #[test]
    fn a_file_beside_the_executable_beats_gamedata_which_beats_the_disc() {
        let temp = Temp::new();
        let cue = temp.disc(b"TESTSA.ALD;1", false, false);
        fs::create_dir(temp.0.join("GAMEDATA")).unwrap();
        fs::write(temp.0.join("GAMEDATA/TESTSA.ALD"), b"gamedata").unwrap();
        fs::write(temp.0.join("GAMEDATA/SYSTEM35.EXE"), b"gamedata runtime").unwrap();
        let files = GameFiles::open(&cue).unwrap();
        assert_eq!(bytes(&files, "TESTSA.ALD"), b"gamedata");
        fs::write(temp.0.join("testSA.ald"), b"root").unwrap();
        let files = GameFiles::open(&cue).unwrap();
        assert_eq!(bytes(&files, "TESTSA.ALD"), b"root");
        assert_eq!(bytes(&files, "SYSTEM35.EXE"), b"gamedata runtime");
    }
    #[test]
    fn an_update_beside_a_complete_gamedata_folder_replaces_its_file() {
        // A player who copied GAMEDATA out of the disc and then put the
        // official update beside the executable must get the update.
        let temp = Temp::new();
        fs::create_dir(temp.0.join("GAMEDATA")).unwrap();
        fs::write(temp.0.join("GAMEDATA/testSA.ALD"), b"old").unwrap();
        fs::write(temp.0.join("GAMEDATA/testGA.ALD"), b"graphics").unwrap();
        fs::write(temp.0.join("TESTSA.ALD"), b"update").unwrap();
        let files = GameFiles::open(&temp.0).unwrap();
        assert_eq!(bytes(&files, "testSA.ALD"), b"update");
        assert_eq!(bytes(&files, "testGA.ALD"), b"graphics");
        assert_eq!(
            files.directory(),
            temp.0.join("GAMEDATA").canonicalize().unwrap()
        );
        fs::write(temp.0.join("testSA.ald"), b"second spelling").unwrap();
        if fs::read_dir(&temp.0).unwrap().count() == 3 {
            assert!(GameFiles::open(&temp.0).is_err());
        }
    }
    #[test]
    fn primary_japanese_names_use_shift_jis_and_unsafe_decoded_names_fail() {
        let temp = Temp::new();
        let cue = temp.disc(b"\x8b\x53\x92\x7b\x89\xa4SA.ALD;1", false, false);
        assert_eq!(
            bytes(&GameFiles::open(&cue).unwrap(), "鬼畜王SA.ALD"),
            b"scenario"
        );
        assert_eq!(
            decode_name(b"\x83\x5cSA.ALD", NameEncoding::Primary).unwrap(),
            "ソSA.ALD"
        );
        assert!(decode_name(b"..\\file", NameEncoding::Primary).is_err());
        assert!(decode_name(b"\x81", NameEncoding::Primary).is_err());
    }
    #[test]
    fn a_disc_with_two_spellings_of_one_file_or_two_game_tracks_is_refused() {
        let temp = Temp::new();
        let image = iso_fixture::image(
            &[(b"TESTSA.ALD;1", b"one"), (b"testsa.ald;1", b"two")],
            false,
        );
        fs::write(temp.0.join("DISC.img"), &image).unwrap();
        let cue = temp.0.join("DISC.cue");
        fs::write(
            &cue,
            "FILE DISC.img BINARY
TRACK 1 MODE1/2048
INDEX 1 00:00:00
",
        )
        .unwrap();
        let error = GameFiles::open(&cue).unwrap_err().to_string();
        assert!(error.contains("duplicate game file name"), "{error}");

        let image = iso_fixture::image(&[(b"TESTSA.ALD;1", b"scenario")], false);
        fs::write(temp.0.join("DISC.img"), &image).unwrap();
        fs::write(temp.0.join("SECOND.img"), &image).unwrap();
        fs::write(
            &cue,
            "FILE DISC.img BINARY
TRACK 1 MODE1/2048
INDEX 1 00:00:00
             FILE SECOND.img BINARY
TRACK 2 MODE1/2048
INDEX 1 00:00:00
",
        )
        .unwrap();
        let error = GameFiles::open(&cue).unwrap_err().to_string();
        assert!(error.contains("exactly one data track"), "{error}");
    }
    #[test]
    fn a_broken_cue_reports_its_error_and_does_not_prevent_a_later_valid_game() {
        let temp = Temp::new();
        fs::write(temp.0.join("00-bad.cue"), b"not a cue").unwrap();
        assert!(GameFiles::open(&temp.0).is_err());
        temp.disc(b"TESTSA.ALD;1", false, true);
        assert_eq!(
            bytes(&GameFiles::open(&temp.0).unwrap(), "TESTSA.ALD"),
            b"scenario"
        );
    }
    #[test]
    fn music_uses_the_game_cue_when_an_unrelated_audio_cue_sorts_first() {
        use std::io::Write;
        use system35_host::music::MusicLibrary;
        let temp = Temp::new();
        let cue = temp.disc(b"TESTSA.ALD;1", false, true);
        let blocks = fs::metadata(temp.0.join("DISC.img")).unwrap().len() / 2352;
        fs::OpenOptions::new()
            .append(true)
            .open(temp.0.join("DISC.img"))
            .unwrap()
            .write_all(&[0x11; 2352])
            .unwrap();
        fs::write(&cue, format!("FILE DISC.img BINARY\nTRACK 1 MODE1/2352\nINDEX 1 00:00:00\nTRACK 2 AUDIO\nINDEX 1 {:02}:{:02}:{:02}\n", blocks / 4500, blocks / 75 % 60, blocks % 75)).unwrap();
        fs::write(temp.0.join("OTHER.bin"), [0x22; 2352]).unwrap();
        fs::write(
            temp.0.join("00-other.cue"),
            "FILE OTHER.bin BINARY\nTRACK 2 AUDIO\nINDEX 1 00:00:00\n",
        )
        .unwrap();
        let files = GameFiles::open(&temp.0).unwrap();
        let selected = MusicLibrary::discover(files.directory(), files.music())
            .unwrap()
            .library
            .unwrap();
        assert_eq!(selected.decode_track(2).unwrap().data, [0x11; 2352]);
        let unrelated = MusicLibrary::discover(files.directory(), None)
            .unwrap()
            .library
            .unwrap();
        assert_eq!(unrelated.decode_track(2).unwrap().data, [0x22; 2352]);
    }
    #[cfg(feature = "desktop")]
    #[test]
    fn runtime_override_uses_the_source_and_refuses_wrong_builds() {
        let temp = Temp::new();
        let cue = temp.disc(b"TESTSA.ALD;1", false, false);
        assert_eq!(
            bytes(&GameFiles::open(&cue).unwrap(), "SYSTEM35.EXE"),
            b"runtime"
        );
        fs::write(temp.0.join("system35.exe"), b"override").unwrap();
        let files = GameFiles::open(&cue).unwrap();
        assert_eq!(bytes(&files, "SYSTEM35.EXE"), b"override");
        assert!(
            files
                .runtime_assets(None)
                .map(|assets| assets.marker)
                .unwrap_err()
                .to_string()
                .contains("--runtime")
        );
        let explicit = temp.0.join("explicit.exe");
        fs::write(&explicit, b"explicit").unwrap();
        assert!(
            files
                .runtime_assets(Some(&explicit))
                .map(|assets| assets.marker)
                .unwrap_err()
                .to_string()
                .contains("expected Japanese System 3.5")
        );
    }
    #[test]
    fn disc_files_match_the_extracted_game_file_for_file() {
        let Some(root) = std::env::var_os("SYSTEM35_SAMPLES") else {
            eprintln!("SKIP ISO corpus: SYSTEM35_SAMPLES is unset");
            return;
        };
        let mut queue = vec![PathBuf::from(root)];
        let mut found = 0;
        while let Some(path) = queue.pop() {
            for entry in fs::read_dir(&path).unwrap() {
                let entry = entry.unwrap();
                let path = entry.path();
                if entry.file_type().unwrap().is_dir() {
                    queue.push(path);
                    continue;
                }
                if entry.file_name() != "DISC.cue" {
                    continue;
                }
                // The tested release has its control extraction two folders up.
                let Some(base) = path.ancestors().nth(3) else {
                    continue;
                };
                let control = base.join("data-track/GAMEDATA");
                if !control.is_dir() {
                    continue;
                }
                let files = GameFiles::open(&path).unwrap();
                let mut hashes = Vec::new();
                assert_eq!(files.names().count(), 9);
                for name in files.names() {
                    let mut actual = Vec::new();
                    files
                        .open_file(name)
                        .unwrap()
                        .read_to_end(&mut actual)
                        .unwrap();
                    let expected = fs::read(control.join(name)).unwrap();
                    assert_eq!(actual, expected);
                    hashes.push((actual.len(), format!("{:x}", Sha256::digest(&actual))));
                }
                hashes.sort();
                // A checkout may convert the manifest's line endings.
                let manifest: Vec<_> = include_str!("../tests/data/iso-hashes.txt")
                    .lines()
                    .filter(|line| !line.trim().is_empty())
                    .collect();
                let actual: Vec<_> = hashes
                    .iter()
                    .map(|(size, hash)| format!("{size} {hash}"))
                    .collect();
                assert_eq!(actual, manifest);
                found += 1;
            }
        }
        assert_eq!(
            found, 1,
            "registered disc and extracted controls are required"
        );
    }
}
