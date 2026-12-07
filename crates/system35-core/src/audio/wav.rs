//! Integer PCM WAVE parsing, with every range checked before PCM allocation.

use super::{Error, MAX_PCM_BYTES, MAX_SOURCE_BYTES, Metadata, Pcm, allocate, check_limit};
use std::io::{Cursor, Read, Seek, SeekFrom};

/// Real files have a handful of chunks; this bounds a walk over a file of
/// empty chunks.
pub const MAX_CHUNKS: u32 = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WavInfo {
    pub metadata: Metadata,
    pub data_offset: u64,
    pub data_len: u64,
}

pub fn decode(bytes: &[u8]) -> Result<Pcm, Error> {
    read(&mut Cursor::new(bytes), MAX_PCM_BYTES)
}

pub fn metadata(bytes: &[u8]) -> Result<Metadata, Error> {
    Ok(inspect(&mut Cursor::new(bytes), MAX_PCM_BYTES)?.metadata)
}

/// Inspect a seekable source without reading or allocating its PCM payload.
/// `maximum_pcm_bytes` can lower the default safety bound.
pub fn inspect(reader: &mut (impl Read + Seek), maximum_pcm_bytes: u64) -> Result<WavInfo, Error> {
    let length = reader.seek(SeekFrom::End(0))?;
    check_limit("source bytes", length, MAX_SOURCE_BYTES)?;
    range(0, 12, length)?;
    reader.seek(SeekFrom::Start(0))?;
    let mut header = [0; 12];
    reader.read_exact(&mut header)?;
    if &header[..4] != b"RIFF" || &header[8..] != b"WAVE" {
        return Err(Error::Malformed("expected RIFF/WAVE"));
    }
    let declared = u32::from_le_bytes(header[4..8].try_into().unwrap());
    // Streaming writers leave 0 or 0xFFFFFFFF until they finish; the file
    // length is then the only end.
    let end = if matches!(declared, 0 | u32::MAX) {
        length
    } else {
        u64::from(declared) + 8
    };
    if end < 12 {
        return Err(Error::Malformed("RIFF length is smaller than its header"));
    }
    range(0, end, length)?;
    let mut at = 12;
    let mut format = None;
    let mut payload = None;
    let mut chunks = 0;
    while at < end {
        chunks += 1;
        check_limit("WAVE chunks", chunks, u64::from(MAX_CHUNKS))?;
        range(at, 8, end)?;
        reader.seek(SeekFrom::Start(at))?;
        let mut chunk = [0; 8];
        reader.read_exact(&mut chunk)?;
        let mut size = u64::from(u32::from_le_bytes(chunk[4..].try_into().unwrap()));
        let start = at + 8;
        if &chunk[..4] == b"data" && size == u64::from(u32::MAX) {
            size = end - start;
        }
        range(start, size, end)?;
        match &chunk[..4] {
            b"fmt " => {
                if format.is_some() {
                    return Err(Error::Malformed("duplicate WAVE format"));
                }
                if size < 16 {
                    return Err(Error::Malformed("short WAVE format"));
                }
                let mut bytes = [0; 40];
                let read = size.min(40) as usize;
                reader.read_exact(&mut bytes[..read])?;
                format = Some(parse_format(&bytes[..read])?);
            }
            b"data" => {
                if payload.is_some() {
                    return Err(Error::Malformed("duplicate WAVE data"));
                }
                check_limit("PCM bytes", size, maximum_pcm_bytes.min(MAX_PCM_BYTES))?;
                payload = Some((start, size));
            }
            _ => {}
        }
        // RIFF chunks have an external padding byte when their payload is odd.
        // Some writers omit it after the last chunk.
        if start + size == end {
            break;
        }
        range(start, size + (size & 1), end)?;
        at = start + size + (size & 1);
    }
    let (mut metadata, align) = format.ok_or(Error::Malformed("missing WAVE format"))?;
    let (data_offset, data_len) = payload.ok_or(Error::Malformed("missing WAVE data"))?;
    if data_len % u64::from(align) != 0 {
        return Err(Error::Malformed("WAVE data ends inside a frame"));
    }
    metadata.frame_count = data_len / u64::from(align);
    Ok(WavInfo {
        metadata,
        data_offset,
        data_len,
    })
}

pub fn read(reader: &mut (impl Read + Seek), maximum_pcm_bytes: u64) -> Result<Pcm, Error> {
    let info = inspect(reader, maximum_pcm_bytes)?;
    // inspect checks both the real file range and the output bound first.
    let mut data = allocate(info.data_len)?;
    reader.seek(SeekFrom::Start(info.data_offset))?;
    reader.read_exact(&mut data)?;
    Ok(Pcm {
        sample_rate: info.metadata.sample_rate,
        channels: info.metadata.channels,
        bits_per_sample: info.metadata.bits_per_sample,
        data,
    })
}

/// KSDATAFORMAT_SUBTYPE_PCM after its leading format tag.
const PCM_SUBTYPE_TAIL: [u8; 14] = [
    0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71,
];

fn parse_format(bytes: &[u8]) -> Result<(Metadata, u16), Error> {
    let word = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
    let dword = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let integer_pcm = match word(0) {
        1 => true,
        // WAVE_FORMAT_EXTENSIBLE names its real format in a subtype GUID.
        0xfffe => bytes.len() >= 40 && word(24) == 1 && bytes[26..40] == PCM_SUBTYPE_TAIL,
        _ => false,
    };
    if !integer_pcm {
        return Err(Error::Unsupported("WAVE format is not integer PCM"));
    }
    let channels = word(2);
    let sample_rate = dword(4);
    let bits_per_sample = word(14);
    if channels == 0 || sample_rate == 0 {
        return Err(Error::Malformed("zero WAVE channels or rate"));
    }
    check_limit("channels", u64::from(channels), 8)?;
    check_limit("sample rate", u64::from(sample_rate), 192_000)?;
    if !matches!(bits_per_sample, 8 | 16 | 24 | 32) {
        return Err(Error::Unsupported("WAVE PCM bit depth"));
    }
    let align = channels * (bits_per_sample / 8);
    if word(12) != align || dword(8) != sample_rate * u32::from(align) {
        return Err(Error::Malformed(
            "inconsistent WAVE block alignment or byte rate",
        ));
    }
    Ok((
        Metadata {
            sample_rate,
            channels,
            bits_per_sample,
            frame_count: 0,
        },
        align,
    ))
}

fn range(offset: u64, needed: u64, end: u64) -> Result<(), Error> {
    if needed > end.saturating_sub(offset) || offset > end {
        return Err(Error::Truncated {
            offset,
            needed,
            available: end.saturating_sub(offset),
        });
    }
    Ok(())
}
