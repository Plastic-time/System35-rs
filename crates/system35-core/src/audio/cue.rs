//! BINARY cue sheets and bounded streams over 2352-byte CD sectors.
//!
//! Track numbers are the physical disc numbers. A track spans INDEX 01 to
//! the next INDEX 01 in its file, or to EOF for the last track in that file.
//! INDEX 00 is retained; PREGAP and POSTGAP describe sectors absent from the
//! raw file. A data track with 2048- or 2336-byte sectors is accepted only in
//! a FILE of its own, since every audio extent is counted in 2352-byte sectors.

use super::{Error, MAX_PCM_BYTES, Metadata, Pcm, allocate, check_limit};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::PathBuf;

pub const SECTOR_BYTES: u64 = 2352;
pub const MAX_CUE_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackMode {
    Audio,
    Mode1Raw,
    Mode2Raw,
    Mode1Cooked,
    /// MODE2/2048 or MODE2/2336: a data track never read here.
    Cooked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Index {
    pub number: u8,
    pub sector: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Track {
    pub number: u16,
    pub mode: TrackMode,
    pub file_index: usize,
    pub indices: Vec<Index>,
    pub pregap_sectors: u64,
}

impl Track {
    pub fn index(&self, number: u8) -> Option<u64> {
        self.indices
            .iter()
            .find(|index| index.number == number)
            .map(|index| index.sector)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CueSheet {
    /// Paths are relative to the cue's directory, without parent components.
    pub files: Vec<PathBuf>,
    pub tracks: Vec<Track>,
}

impl CueSheet {
    pub fn parse(text: &str) -> Result<Self, Error> {
        check_limit("cue bytes", text.len() as u64, MAX_CUE_BYTES as u64)?;
        let mut sheet = Self {
            files: Vec::new(),
            tracks: Vec::new(),
        };
        let mut current_file = None;
        for (number, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let line_number = number + 1;
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let (command, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            let bad = |reason| Error::Cue {
                line: line_number,
                reason,
            };
            match command.to_ascii_uppercase().as_str() {
                "REM" | "TITLE" | "PERFORMER" | "SONGWRITER" | "CATALOG" | "ISRC"
                | "CDTEXTFILE" => {}
                // Pre-emphasis (PRE) is not undone; such discs are rare.
                "FLAGS"
                    if !rest.trim().is_empty()
                        && rest.split_whitespace().all(|flag| {
                            ["DCP", "4CH", "PRE", "SCMS"]
                                .iter()
                                .any(|known| flag.eq_ignore_ascii_case(known))
                        }) => {}
                "FILE" => {
                    if sheet.files.len() >= 99 {
                        return Err(bad("too many files"));
                    }
                    let rest = rest.trim();
                    let (name, kind) = if let Some(rest) = rest.strip_prefix('"') {
                        rest.split_once('"')
                            .ok_or_else(|| bad("unterminated filename"))?
                    } else {
                        rest.split_once(char::is_whitespace)
                            .ok_or_else(|| bad("missing file type"))?
                    };
                    if !kind.trim().eq_ignore_ascii_case("BINARY") {
                        return Err(bad("only BINARY raw images are supported"));
                    }
                    let path =
                        relative_path(name).ok_or_else(|| bad("unsafe or empty filename"))?;
                    if sheet.files.contains(&path) {
                        return Err(bad("duplicate FILE"));
                    }
                    sheet.files.push(path);
                    current_file = Some(sheet.files.len() - 1);
                }
                "TRACK" => {
                    let parts: Vec<_> = rest.split_whitespace().collect();
                    if parts.len() != 2 {
                        return Err(bad("expected track number and mode"));
                    }
                    let track = parts[0]
                        .parse::<u16>()
                        .map_err(|_| bad("invalid track number"))?;
                    if !(1..=99).contains(&track)
                        || sheet.tracks.last().is_some_and(|last| last.number >= track)
                    {
                        return Err(bad("physical track numbers must increase within 1..99"));
                    }
                    let mode = match parts[1].to_ascii_uppercase().as_str() {
                        "AUDIO" => TrackMode::Audio,
                        "MODE1/2352" => TrackMode::Mode1Raw,
                        "MODE2/2352" => TrackMode::Mode2Raw,
                        "MODE1/2048" => TrackMode::Mode1Cooked,
                        "MODE2/2048" | "MODE2/2336" => TrackMode::Cooked,
                        _ => return Err(bad("unsupported track sector mode")),
                    };
                    sheet.tracks.push(Track {
                        number: track,
                        mode,
                        file_index: current_file.ok_or_else(|| bad("TRACK precedes FILE"))?,
                        indices: Vec::new(),
                        pregap_sectors: 0,
                    });
                }
                "POSTGAP" => {
                    let track = sheet
                        .tracks
                        .last()
                        .ok_or_else(|| bad("postgap precedes TRACK"))?;
                    let parts: Vec<_> = rest.split_whitespace().collect();
                    if parts.len() != 1 || sectors(parts[0]).is_none() || track.indices.is_empty() {
                        return Err(bad("invalid POSTGAP"));
                    }
                }
                "INDEX" | "PREGAP" => {
                    let track = sheet
                        .tracks
                        .last_mut()
                        .ok_or_else(|| bad("index or pregap precedes TRACK"))?;
                    if Some(track.file_index) != current_file {
                        return Err(bad("index has no track in this file"));
                    }
                    let parts: Vec<_> = rest.split_whitespace().collect();
                    if command.eq_ignore_ascii_case("PREGAP") {
                        if parts.len() != 1
                            || track.pregap_sectors != 0
                            || !track.indices.is_empty()
                        {
                            return Err(bad("invalid or repeated PREGAP"));
                        }
                        track.pregap_sectors =
                            sectors(parts[0]).ok_or_else(|| bad("invalid pregap time"))?;
                    } else {
                        if parts.len() != 2 {
                            return Err(bad("expected index number and time"));
                        }
                        let index = parts[0]
                            .parse::<u8>()
                            .map_err(|_| bad("invalid index number"))?;
                        let sector = sectors(parts[1]).ok_or_else(|| bad("invalid index time"))?;
                        if index > 99
                            || track
                                .indices
                                .last()
                                .is_some_and(|last| last.number >= index || last.sector > sector)
                        {
                            return Err(bad("indices must increase in number and time"));
                        }
                        track.indices.push(Index {
                            number: index,
                            sector,
                        });
                    }
                }
                _ => return Err(bad("unsupported cue directive")),
            }
        }
        if sheet.tracks.is_empty() {
            return Err(Error::Malformed("cue has no tracks"));
        }
        for (position, track) in sheet.tracks.iter().enumerate() {
            track
                .index(1)
                .ok_or(Error::Malformed("cue track has no INDEX 01"))?;
            if let Some(previous) = position
                .checked_sub(1)
                .and_then(|index| sheet.tracks.get(index))
                && previous.file_index == track.file_index
                // Every index of a track, INDEX 00 included, follows every
                // index of the track before it in the same file.
                && previous.indices.last().is_some_and(|last| {
                    track
                        .indices
                        .first()
                        .is_some_and(|first| last.sector > first.sector)
                })
            {
                return Err(Error::Malformed("cue track times move backwards"));
            }
        }
        if sheet
            .files
            .iter()
            .enumerate()
            .any(|(file, _)| !sheet.tracks.iter().any(|track| track.file_index == file))
        {
            return Err(Error::Malformed("cue FILE has no tracks"));
        }
        if sheet.tracks.iter().any(|cooked| {
            matches!(cooked.mode, TrackMode::Cooked | TrackMode::Mode1Cooked)
                && sheet
                    .tracks
                    .iter()
                    .any(|other| other.file_index == cooked.file_index && other.mode != cooked.mode)
        }) {
            return Err(Error::Unsupported(
                "a cooked data track shares its file with raw sectors",
            ));
        }
        Ok(sheet)
    }

    pub fn track(&self, physical_track: u16) -> Result<&Track, Error> {
        self.tracks
            .iter()
            .find(|track| track.number == physical_track)
            .ok_or(Error::MissingTrack(physical_track))
    }

    /// Validate the selected file's complete table before opening a range.
    pub fn track_range(&self, physical_track: u16, file_length: u64) -> Result<(u64, u64), Error> {
        let track = self.track(physical_track)?;
        if track.mode != TrackMode::Audio {
            return Err(Error::DataTrack(physical_track));
        }
        if !file_length.is_multiple_of(SECTOR_BYTES) {
            return Err(Error::Malformed("raw image has a partial sector"));
        }
        let file_sectors = file_length / SECTOR_BYTES;
        for entry in self
            .tracks
            .iter()
            .filter(|entry| entry.file_index == track.file_index)
        {
            if entry
                .indices
                .iter()
                .any(|index| index.sector > file_sectors)
            {
                return Err(Error::Truncated {
                    offset: file_length,
                    needed: SECTOR_BYTES,
                    available: 0,
                });
            }
        }
        let start = track
            .index(1)
            .ok_or(Error::Malformed("cue track has no INDEX 01"))?;
        let end = self
            .tracks
            .iter()
            .find(|next| next.file_index == track.file_index && next.number > track.number)
            .and_then(|next| next.index(1))
            .unwrap_or(file_sectors);
        if start >= end {
            return Err(Error::Malformed("cue audio track is empty or reversed"));
        }
        Ok((start * SECTOR_BYTES, (end - start) * SECTOR_BYTES))
    }
}

fn relative_path(name: &str) -> Option<PathBuf> {
    if name.is_empty() || name.starts_with(['/', '\\']) || name.contains([':', '\0']) {
        return None;
    }
    let mut path = PathBuf::new();
    for part in name.split(['/', '\\']) {
        if part.is_empty() || part == ".." {
            return None;
        }
        if part != "." {
            path.push(part);
        }
    }
    (!path.as_os_str().is_empty()).then_some(path)
}

fn sectors(text: &str) -> Option<u64> {
    let mut parts = text.split(':');
    let minute = parts.next()?.parse::<u64>().ok()?;
    let second = parts.next()?.parse::<u64>().ok()?;
    let frame = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() || second >= 60 || frame >= 75 {
        return None;
    }
    minute
        .checked_mul(60)?
        .checked_add(second)?
        .checked_mul(75)?
        .checked_add(frame)
}

/// A seekable view that cannot read a preceding data track or the next track.
pub struct RawTrackReader<R> {
    reader: R,
    start: u64,
    length: u64,
    position: u64,
}

impl<R: Read + Seek> RawTrackReader<R> {
    pub fn new(mut reader: R, sheet: &CueSheet, physical_track: u16) -> Result<Self, Error> {
        let length = reader.seek(SeekFrom::End(0))?;
        let (start, length) = sheet.track_range(physical_track, length)?;
        reader.seek(SeekFrom::Start(start))?;
        Ok(Self {
            reader,
            start,
            length,
            position: 0,
        })
    }
    pub fn metadata(&self) -> Metadata {
        Metadata {
            sample_rate: 44_100,
            channels: 2,
            bits_per_sample: 16,
            frame_count: self.length / 4,
        }
    }
    pub fn byte_len(&self) -> u64 {
        self.length
    }
    pub fn decode(mut self, maximum_pcm_bytes: u64) -> Result<Pcm, Error> {
        check_limit(
            "PCM bytes",
            self.length,
            maximum_pcm_bytes.min(MAX_PCM_BYTES),
        )?;
        self.seek(SeekFrom::Start(0))?;
        let mut data = allocate(self.length)?;
        self.read_exact(&mut data)?;
        Ok(Pcm {
            sample_rate: 44_100,
            channels: 2,
            bits_per_sample: 16,
            data,
        })
    }
}

impl<R: Read + Seek> Read for RawTrackReader<R> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        let count = (output.len() as u64).min(self.length - self.position) as usize;
        if count == 0 {
            return Ok(0);
        }
        let read = self.reader.read(&mut output[..count])?;
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "raw image shortened during read",
            ));
        }
        self.position += read as u64;
        Ok(read)
    }
}

impl<R: Read + Seek> Seek for RawTrackReader<R> {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let position = match from {
            SeekFrom::Start(value) => i128::from(value),
            SeekFrom::Current(value) => i128::from(self.position) + i128::from(value),
            SeekFrom::End(value) => i128::from(self.length) + i128::from(value),
        };
        if position < 0 || position > i128::from(self.length) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "seek outside raw audio track",
            ));
        }
        let position = position as u64;
        self.reader.seek(SeekFrom::Start(self.start + position))?;
        self.position = position;
        Ok(position)
    }
}
