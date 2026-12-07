//! Discovery and decoding of a player's own disc image or numbered tracks.
//! No code in this module opens an audio device or changes device volume.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use system35_core::audio::cue::{CueSheet, MAX_CUE_BYTES, RawTrackReader, TrackMode};
use system35_core::audio::{self, Metadata, Pcm};

mod compressed;

const MAX_DIRECTORIES: usize = 128;
const MAX_DIRECTORY_ENTRIES: usize = 2048;

#[derive(Debug)]
pub enum Error {
    Audio(audio::Error),
    Io(std::io::Error),
    Decode(String),
    Ambiguous(Vec<PathBuf>),
    SearchLimit(&'static str),
    InvalidSource(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Audio(error) => error.fmt(f),
            Self::Io(error) => error.fmt(f),
            Self::Decode(error) => write!(f, "cannot decode music: {error}"),
            Self::Ambiguous(paths) => {
                f.write_str("conflicting music sources:")?;
                for path in paths {
                    write!(f, " {}", path.display())?;
                }
                Ok(())
            }
            Self::SearchLimit(reason) => write!(f, "music search limit: {reason}"),
            Self::InvalidSource(reason) => write!(f, "invalid music source: {reason}"),
        }
    }
}
impl std::error::Error for Error {}
impl From<audio::Error> for Error {
    fn from(error: audio::Error) -> Self {
        Self::Audio(error)
    }
}
impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

#[derive(Debug)]
pub struct Discovery {
    pub library: Option<MusicLibrary>,
    /// Actual directories inspected, in stable search order. Empty music is
    /// a normal result; the caller can report one notice using this list.
    pub searched: Vec<PathBuf>,
}

#[derive(Debug)]
enum Source {
    Cue {
        path: PathBuf,
        sheet: CueSheet,
        files: Vec<PathBuf>,
    },
    Tracks {
        directory: PathBuf,
        files: BTreeMap<u16, PathBuf>,
    },
}

#[derive(Debug)]
pub struct MusicLibrary {
    source: Source,
    metadata: RefCell<BTreeMap<u16, Metadata>>,
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub source_bytes: u64,
    pub pcm_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            source_bytes: audio::MAX_SOURCE_BYTES,
            pcm_bytes: audio::MAX_PCM_BYTES,
        }
    }
}

impl MusicLibrary {
    /// Search the game and at most three named parents, excluding common
    /// collection/system roots. Each root is visited breadth-first to depth
    /// two. A `free-distribution*` folder is an inclusive parent boundary.
    /// Paths and entries are sorted case-insensitively, then by native name.
    /// Valid cue/raw sources take priority over ripped-track directories.
    /// Conflicting sources of the selected kind are rejected, never guessed.
    pub fn discover(game: &Path, override_path: Option<&Path>) -> Result<Discovery, Error> {
        if let Some(path) = override_path {
            let path = path.canonicalize()?;
            if path.is_file() {
                if !extension(&path).eq_ignore_ascii_case("cue") {
                    return Err(Error::InvalidSource("a file override must be a cue sheet"));
                }
                let library = Self::from_cue(&path)?;
                return Ok(Discovery {
                    library: Some(library),
                    searched: vec![path.parent().unwrap_or(&path).to_owned()],
                });
            }
            return Self::search(&[path]);
        }
        let game = game.canonicalize()?;
        if !game.is_dir() {
            return Err(Error::InvalidSource("game path is not a directory"));
        }
        let mut roots = vec![game.clone()];
        let mut current = game;
        for _ in 0..3 {
            if distribution_boundary(&current) {
                break;
            }
            let Some(parent) = current.parent().filter(|parent| parent.parent().is_some()) else {
                break;
            };
            if collection_boundary(parent) {
                break;
            }
            roots.push(parent.to_owned());
            current = parent.to_owned();
        }
        Self::search(&roots)
    }

    fn search(roots: &[PathBuf]) -> Result<Discovery, Error> {
        let mut searched = Vec::new();
        let mut seen = BTreeSet::new();
        let mut cues = BTreeMap::new();
        let mut ripped = BTreeMap::new();
        let mut ripped_conflicts = Vec::new();
        for root in roots {
            let mut queue = VecDeque::from([(root.clone(), 0)]);
            while let Some((directory, depth)) = queue.pop_front() {
                // A directory already visited via a child root may still need
                // deeper traversal from this root, so only skip its inspection.
                let fresh = seen.insert(directory.clone());
                if fresh {
                    if searched.len() == MAX_DIRECTORIES {
                        return Err(Error::SearchLimit("more than 128 directories"));
                    }
                    searched.push(directory.clone());
                }
                let entries = entries(&directory)?;
                let mut tracks = BTreeMap::new();
                for entry in entries {
                    let path = entry.path();
                    let kind = entry.file_type()?;
                    if kind.is_symlink() {
                        continue;
                    }
                    if kind.is_dir() {
                        if depth < 2 && !collection_boundary(&path) {
                            queue.push_back((path, depth + 1));
                        }
                    } else if fresh && kind.is_file() {
                        let ext = extension(&path);
                        if ext == "cue" {
                            match Self::from_cue(&path) {
                                Ok(library) => {
                                    cues.insert(path, library);
                                }
                                // A cue without its image is not an available source.
                                Err(Error::Io(error))
                                    if error.kind() == std::io::ErrorKind::NotFound => {}
                                // Unsupported cue layouts do not hide otherwise
                                // usable numbered rips in an automatic search.
                                Err(Error::Audio(audio::Error::Unsupported(_))) => {}
                                Err(error) => return Err(error),
                            }
                        } else if matches!(ext.as_str(), "wav" | "flac" | "ogg" | "mp3")
                            && let Some(track) = numbered_track(&path)
                            && track >= 2
                            && let Some(previous) = tracks.insert(track, path.clone())
                        {
                            ripped_conflicts.extend([previous, path]);
                        }
                    }
                }
                if !tracks.is_empty() {
                    ripped.insert(
                        directory.clone(),
                        Self {
                            source: Source::Tracks {
                                directory,
                                files: tracks,
                            },
                            metadata: RefCell::new(BTreeMap::new()),
                        },
                    );
                }
            }
        }
        let candidates = if cues.is_empty() {
            if !ripped_conflicts.is_empty() {
                return Err(Error::Ambiguous(ripped_conflicts));
            }
            ripped
        } else {
            cues
        };
        if candidates.len() > 1 {
            return Err(Error::Ambiguous(candidates.into_keys().collect()));
        }
        Ok(Discovery {
            library: candidates.into_values().next(),
            searched,
        })
    }

    fn from_cue(path: &Path) -> Result<Self, Error> {
        let file = File::open(path)?;
        if file.metadata()?.len() > MAX_CUE_BYTES as u64 {
            return Err(audio::Error::Limit {
                resource: "cue bytes",
                actual: file.metadata()?.len(),
                maximum: MAX_CUE_BYTES as u64,
            }
            .into());
        }
        let mut text = String::new();
        file.take(MAX_CUE_BYTES as u64 + 1)
            .read_to_string(&mut text)?;
        let sheet = CueSheet::parse(&text).map_err(|error| match error {
            audio::Error::Cue { reason, .. }
                if matches!(
                    reason,
                    "only BINARY raw images are supported"
                        | "unsupported track sector mode"
                        | "unsupported cue directive"
                ) =>
            {
                Error::Audio(audio::Error::Unsupported(reason))
            }
            error => Error::Audio(error),
        })?;
        let parent = path
            .parent()
            .ok_or(Error::InvalidSource("cue has no parent directory"))?
            .canonicalize()?;
        let mut files = Vec::new();
        for relative in &sheet.files {
            let raw = parent.join(relative).canonicalize()?;
            if !raw.starts_with(&parent) {
                return Err(Error::InvalidSource("cue image leaves its directory"));
            }
            if !matches!(extension(&raw).as_str(), "img" | "bin") {
                return Err(Error::Audio(audio::Error::Unsupported(
                    "cue image must have .img or .bin extension",
                )));
            }
            let file = File::open(&raw)?;
            let length = file.metadata()?.len();
            for track in sheet
                .tracks
                .iter()
                .filter(|track| track.file_index == files.len() && track.mode == TrackMode::Audio)
            {
                sheet.track_range(track.number, length)?;
            }
            files.push(raw);
        }
        if !sheet
            .tracks
            .iter()
            .any(|track| track.number >= 2 && track.mode == TrackMode::Audio)
        {
            return Err(Error::Audio(audio::Error::Unsupported(
                "cue has no playable music tracks",
            )));
        }
        Ok(Self {
            source: Source::Cue {
                path: path.to_owned(),
                sheet,
                files,
            },
            metadata: RefCell::new(BTreeMap::new()),
        })
    }

    pub fn path(&self) -> &Path {
        match &self.source {
            Source::Cue { path, .. } => path,
            Source::Tracks { directory, .. } => directory,
        }
    }

    pub fn tracks(&self) -> Vec<u16> {
        match &self.source {
            Source::Cue { sheet, .. } => sheet
                .tracks
                .iter()
                .filter(|track| track.number >= 2 && track.mode == TrackMode::Audio)
                .map(|track| track.number)
                .collect(),
            Source::Tracks { files, .. } => files.keys().copied().collect(),
        }
    }

    pub fn track_metadata(&self, physical_track: u16) -> Result<Metadata, Error> {
        if physical_track == 1 {
            return Err(audio::Error::DataTrack(1).into());
        }
        if let Some(metadata) = self.metadata.borrow().get(&physical_track) {
            return Ok(*metadata);
        }
        let metadata = match &self.source {
            Source::Cue { sheet, files, .. } => {
                let track = sheet.track(physical_track)?;
                RawTrackReader::new(File::open(&files[track.file_index])?, sheet, physical_track)?
                    .metadata()
            }
            Source::Tracks { files, .. } => {
                let path = files
                    .get(&physical_track)
                    .ok_or(audio::Error::MissingTrack(physical_track))?;
                if extension(path) == "wav" {
                    audio::wav::inspect(&mut File::open(path)?, audio::MAX_PCM_BYTES)?.metadata
                } else {
                    compressed::metadata(path, Limits::default())?
                }
            }
        };
        self.metadata.borrow_mut().insert(physical_track, metadata);
        Ok(metadata)
    }

    pub fn decode_track(&self, physical_track: u16) -> Result<Pcm, Error> {
        self.decode_track_with_limits(physical_track, Limits::default())
    }

    pub fn decode_track_with_limits(
        &self,
        physical_track: u16,
        limits: Limits,
    ) -> Result<Pcm, Error> {
        if physical_track == 1 {
            return Err(audio::Error::DataTrack(1).into());
        }
        match &self.source {
            Source::Cue { sheet, files, .. } => {
                let track = sheet.track(physical_track)?;
                Ok(RawTrackReader::new(
                    File::open(&files[track.file_index])?,
                    sheet,
                    physical_track,
                )?
                .decode(limits.pcm_bytes)?)
            }
            Source::Tracks { files, .. } => {
                let path = files
                    .get(&physical_track)
                    .ok_or(audio::Error::MissingTrack(physical_track))?;
                if extension(path) == "wav" {
                    compressed::check_size(
                        "source bytes",
                        fs::metadata(path)?.len(),
                        limits.source_bytes.min(audio::MAX_SOURCE_BYTES),
                    )?;
                    Ok(audio::wav::read(&mut File::open(path)?, limits.pcm_bytes)?)
                } else {
                    compressed::decode(path, limits)
                }
            }
        }
    }
}

fn entries(directory: &Path) -> Result<Vec<fs::DirEntry>, Error> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(directory)? {
        if entries.len() == MAX_DIRECTORY_ENTRIES {
            return Err(Error::SearchLimit("more than 2048 entries in a directory"));
        }
        entries.push(entry?);
    }
    entries.sort_by_key(|entry| {
        (
            entry.file_name().to_string_lossy().to_lowercase(),
            entry.file_name(),
        )
    });
    Ok(entries)
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// Only the final ASCII decimal run in a filename stem is a physical track.
fn numbered_track(path: &Path) -> Option<u16> {
    let name = path.file_stem()?.to_str()?;
    let start = name
        .as_bytes()
        .iter()
        .rposition(|byte| !byte.is_ascii_digit())
        .map_or(0, |index| index + 1);
    if start == name.len() {
        return None;
    }
    let track = name[start..].parse::<u16>().ok()?;
    (1..=99).contains(&track).then_some(track)
}

fn distribution_boundary(path: &Path) -> bool {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    name.starts_with("free-distribution") || name.starts_with("free distribution")
}

fn collection_boundary(path: &Path) -> bool {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    matches!(
        name.as_str(),
        "games"
            | "galgame"
            | "users"
            | "home"
            | "desktop"
            | "documents"
            | "downloads"
            | "program files"
            | "program files (x86)"
            | "tmp"
            | "temp"
    )
}
