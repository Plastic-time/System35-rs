//! PCM data and bounded readers. This module never opens an audio device.

use std::collections::TryReserveError;
use std::fmt;
use std::time::Duration;

pub mod completion;
pub mod cue;
pub mod wav;

/// A host safety bound for a decoded track, not a native engine limit.
pub const MAX_PCM_BYTES: u64 = 256 * 1024 * 1024;
/// A host safety bound for a WAV or compressed source. Raw discs are streamed.
pub const MAX_SOURCE_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug)]
pub enum Error {
    Truncated {
        offset: u64,
        needed: u64,
        available: u64,
    },
    Malformed(&'static str),
    Unsupported(&'static str),
    Limit {
        resource: &'static str,
        actual: u64,
        maximum: u64,
    },
    Cue {
        line: usize,
        reason: &'static str,
    },
    MissingTrack(u16),
    DataTrack(u16),
    Allocation(TryReserveError),
    Io(std::io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated {
                offset,
                needed,
                available,
            } => write!(
                f,
                "truncated audio at {offset:#x}: need {needed} bytes, have {available}"
            ),
            Self::Malformed(reason) => write!(f, "invalid audio: {reason}"),
            Self::Unsupported(reason) => write!(f, "unsupported audio: {reason}"),
            Self::Limit {
                resource,
                actual,
                maximum,
            } => {
                write!(f, "audio {resource} {actual} exceeds limit {maximum}")
            }
            Self::Cue { line, reason } => write!(f, "invalid cue line {line}: {reason}"),
            Self::MissingTrack(track) => write!(f, "physical CD track {track} is missing"),
            Self::DataTrack(track) => write!(f, "physical CD track {track} is not audio"),
            Self::Allocation(error) => write!(f, "cannot allocate audio storage: {error}"),
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Allocation(error) => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Metadata {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub frame_count: u64,
}

impl Metadata {
    pub fn block_align(self) -> u16 {
        self.channels.saturating_mul(self.bits_per_sample / 8)
    }

    pub fn duration(self) -> Duration {
        if self.sample_rate == 0 {
            return Duration::ZERO;
        }
        let rate = u64::from(self.sample_rate);
        Duration::new(
            self.frame_count / rate,
            ((self.frame_count % rate) * 1_000_000_000 / rate) as u32,
        )
    }

    /// Whole milliseconds, truncated as in integer position queries.
    pub fn duration_ms(self) -> u64 {
        self.duration().as_millis().min(u128::from(u64::MAX)) as u64
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pcm {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    /// Interleaved samples: unsigned 8-bit, otherwise signed little-endian.
    /// WAV and CDDA readers preserve the source bytes exactly.
    pub data: Vec<u8>,
}

impl Pcm {
    pub fn block_align(&self) -> u16 {
        self.channels.saturating_mul(self.bits_per_sample / 8)
    }
    pub fn frame_count(&self) -> u64 {
        (self.data.len() as u64)
            .checked_div(u64::from(self.block_align()))
            .unwrap_or(0)
    }
    pub fn metadata(&self) -> Metadata {
        Metadata {
            sample_rate: self.sample_rate,
            channels: self.channels,
            bits_per_sample: self.bits_per_sample,
            frame_count: self.frame_count(),
        }
    }
    pub fn duration(&self) -> Duration {
        self.metadata().duration()
    }
    pub fn duration_ms(&self) -> u64 {
        self.metadata().duration_ms()
    }
}

pub(crate) fn check_limit(resource: &'static str, actual: u64, maximum: u64) -> Result<(), Error> {
    if actual > maximum {
        return Err(Error::Limit {
            resource,
            actual,
            maximum,
        });
    }
    Ok(())
}

pub(crate) fn allocate(length: u64) -> Result<Vec<u8>, Error> {
    let length =
        usize::try_from(length).map_err(|_| Error::Malformed("unaddressable PCM length"))?;
    let mut data = Vec::new();
    data.try_reserve_exact(length).map_err(Error::Allocation)?;
    data.resize(length, 0);
    Ok(data)
}

/// The verified subset of SQ: two mono unsigned-8-bit streams at one rate.
/// The shorter side is padded with the native unsigned silence byte, 0x80.
pub fn stereo(left: &Pcm, right: &Pcm) -> Result<Pcm, Error> {
    if left.channels != 1
        || right.channels != 1
        || left.bits_per_sample != 8
        || right.bits_per_sample != 8
        || left.sample_rate == 0
        || left.sample_rate != right.sample_rate
    {
        return Err(Error::Unsupported(
            "SQ requires mono 8-bit sources at the same sample rate",
        ));
    }
    let frames = left.data.len().max(right.data.len()) as u64;
    let length = frames
        .checked_mul(2)
        .ok_or(Error::Malformed("SQ output length overflow"))?;
    check_limit("PCM bytes", length, MAX_PCM_BYTES)?;
    let mut data = allocate(length)?;
    for (index, frame) in data.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        frame[0] = left.data.get(index).copied().unwrap_or(0x80);
        frame[1] = right.data.get(index).copied().unwrap_or(0x80);
    }
    Ok(Pcm {
        sample_rate: left.sample_rate,
        channels: 2,
        bits_per_sample: 8,
        data,
    })
}
