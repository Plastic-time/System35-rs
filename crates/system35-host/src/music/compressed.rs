//! Compressed music is converted to interleaved signed 16-bit LE PCM.

use super::{Error, Limits};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_MP3, CODEC_TYPE_VORBIS, CodecParameters, DecoderOptions};
use symphonia::core::errors::Error as DecodeError;
use symphonia::core::formats::{FormatOptions, FormatReader};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::{Limit, MetadataOptions};
use symphonia::core::probe::Hint;
use system35_core::audio::{self, Metadata, Pcm};

const MAX_PACKET_PCM_BYTES: u64 = 2 * 1024 * 1024;
/// Host metadata limits, separate from PCM storage. Normal tags and artwork
/// remain supported; every allocation also requires an actual source range.
const MAX_METADATA_BYTES: u64 = 16 * 1024 * 1024;
const MAX_METADATA_ENTRIES: u64 = 4096;

struct Stream {
    format: Box<dyn FormatReader>,
    id: u32,
    parameters: CodecParameters,
    metadata: Metadata,
    exact_frames: bool,
}

fn open(path: &Path, limits: Limits) -> Result<Stream, Error> {
    let mut file = File::open(path)?;
    let length = file.metadata()?.len();
    check_size(
        "source bytes",
        length,
        limits.source_bytes.min(audio::MAX_SOURCE_BYTES),
    )?;
    // Demuxers can allocate nested metadata before returning codec parameters.
    // Check those lengths against their real enclosing ranges first.
    let gapless = preflight(&mut file, length)?;
    let source = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|value| value.to_str()) {
        hint.with_extension(extension);
    }
    let result = symphonia::default::get_probe()
        .format(
            &hint,
            source,
            &FormatOptions {
                enable_gapless: gapless,
                ..FormatOptions::default()
            },
            &MetadataOptions {
                limit_metadata_bytes: Limit::Maximum(64 * 1024),
                limit_visual_bytes: Limit::Maximum(0),
            },
        )
        .map_err(decode_error)?;
    let track = result
        .format
        .default_track()
        .ok_or(Error::InvalidSource("compressed source has no audio track"))?;
    let parameters = track.codec_params.clone();
    let sample_rate = parameters
        .sample_rate
        .ok_or(Error::InvalidSource("compressed source has no sample rate"))?;
    let channels = parameters
        .channels
        .ok_or(Error::InvalidSource(
            "compressed source has no channel count",
        ))?
        .count();
    if sample_rate == 0 || channels == 0 {
        return Err(Error::InvalidSource("zero sample rate or channel count"));
    }
    check_size("sample rate", u64::from(sample_rate), 192_000)?;
    check_size("channels", channels as u64, 8)?;
    if let Some(frames) = parameters.max_frames_per_packet {
        check_size(
            "packet PCM bytes",
            frames.saturating_mul(channels as u64 * 2),
            MAX_PACKET_PCM_BYTES,
        )?;
    }
    let metadata = Metadata {
        sample_rate,
        channels: channels as u16,
        bits_per_sample: 16,
        frame_count: 0,
    };
    let id = track.id;
    // MP3 without an explicit Xing/Info count exposes an estimated n_frames.
    // It must neither trim packets nor become a strict decoded-size promise.
    let exact_frames = parameters.codec != CODEC_TYPE_MP3 || gapless;
    let mut stream = Stream {
        format: result.format,
        id,
        parameters,
        metadata,
        exact_frames,
    };
    if stream.exact_frames
        && let Some(frames) = stream.parameters.n_frames
    {
        stream.metadata.frame_count = frame_count(&stream, frames)?;
    }
    check_output(stream.metadata, limits)?;
    Ok(stream)
}

pub(super) fn metadata(path: &Path, limits: Limits) -> Result<Metadata, Error> {
    let mut stream = open(path, limits)?;
    if stream.exact_frames && stream.parameters.n_frames.is_some() {
        return Ok(stream.metadata);
    }
    // Some containers omit the total. Scan packets without invoking a decoder.
    let mut end = stream.parameters.start_ts;
    loop {
        let packet = match stream.format.next_packet() {
            Ok(packet) => packet,
            Err(DecodeError::IoError(error))
                if error.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(error) => return Err(decode_error(error)),
        };
        if packet.track_id() != stream.id {
            continue;
        }
        end = end.max(
            packet
                .ts
                .checked_add(packet.dur)
                .ok_or(Error::InvalidSource("packet timestamp overflow"))?,
        );
        stream.metadata.frame_count =
            frame_count(&stream, end.saturating_sub(stream.parameters.start_ts))?;
        check_output(stream.metadata, limits)?;
    }
    if stream.metadata.frame_count == 0 {
        return Err(Error::InvalidSource(
            "compressed source contains no audio frames",
        ));
    }
    Ok(stream.metadata)
}

pub(super) fn decode(path: &Path, limits: Limits) -> Result<Pcm, Error> {
    let mut stream = open(path, limits)?;
    let expected = stream
        .exact_frames
        .then_some(stream.parameters.n_frames)
        .flatten()
        .map(|_| stream.metadata.frame_count);
    let vorbis = stream.parameters.codec == CODEC_TYPE_VORBIS;
    let mut decoder = symphonia::default::get_codecs()
        .make(&stream.parameters, &DecoderOptions { verify: true })
        .map_err(decode_error)?;
    // Reserve the declared length once (bounded like every later write), then
    // grow geometrically: exact per-packet growth copies the buffer each time.
    let mut data = Vec::new();
    let declared = stream
        .metadata
        .frame_count
        .saturating_mul(u64::from(stream.metadata.block_align()))
        .min(limits.pcm_bytes.min(audio::MAX_PCM_BYTES));
    data.try_reserve_exact(declared as usize)
        .map_err(audio::Error::Allocation)?;
    let mut raw_frames = 0_u64;
    loop {
        let packet = match stream.format.next_packet() {
            Ok(packet) => packet,
            Err(DecodeError::IoError(error))
                if error.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(error) => return Err(decode_error(error)),
        };
        if packet.track_id() != stream.id {
            continue;
        }
        let decoded = decoder.decode(&packet).map_err(decode_error)?;
        if decoded.spec().rate != stream.metadata.sample_rate
            || decoded.spec().channels.count() != usize::from(stream.metadata.channels)
        {
            return Err(Error::InvalidSource(
                "compressed audio format changes within the track",
            ));
        }
        let align = u64::from(stream.metadata.block_align());
        check_size(
            "packet PCM bytes",
            (decoded.capacity() as u64).saturating_mul(align),
            MAX_PACKET_PCM_BYTES,
        )?;
        raw_frames = raw_frames
            .checked_add(decoded.frames() as u64)
            .ok_or(Error::InvalidSource("decoded length overflow"))?;
        // A very short final Vorbis page can leave one padded synthesis
        // block in this decoder version. The validated EOS granule and its
        // declared frame count are the stream's authoritative end boundary.
        let frames = if vorbis {
            expected.map_or(decoded.frames() as u64, |expected| {
                (decoded.frames() as u64).min(expected.saturating_sub(data.len() as u64 / align))
            })
        } else {
            decoded.frames() as u64
        };
        let additional = frames
            .checked_mul(align)
            .ok_or(Error::InvalidSource("decoded length overflow"))?;
        let total = (data.len() as u64)
            .checked_add(additional)
            .ok_or(Error::InvalidSource("decoded length overflow"))?;
        check_size(
            "PCM bytes",
            total,
            limits.pcm_bytes.min(audio::MAX_PCM_BYTES),
        )?;
        // Bound the library conversion buffer and final output before either allocation.
        let mut samples = SampleBuffer::<i16>::new(decoded.capacity() as u64, *decoded.spec());
        samples.copy_interleaved_ref(decoded);
        data.try_reserve(additional as usize)
            .map_err(audio::Error::Allocation)?;
        for sample in samples.samples().iter().take(additional as usize / 2) {
            data.extend_from_slice(&sample.to_le_bytes());
        }
    }
    if decoder.finalize().verify_ok == Some(false) {
        return Err(Error::InvalidSource("compressed audio verification failed"));
    }
    let pcm = Pcm {
        sample_rate: stream.metadata.sample_rate,
        channels: stream.metadata.channels,
        bits_per_sample: 16,
        data,
    };
    if pcm.frame_count() == 0 {
        return Err(Error::InvalidSource(
            "compressed source contains no audio frames",
        ));
    }
    if let Some(expected) = expected
        && pcm.frame_count() != expected
    {
        return Err(Error::Decode(format!(
            "decoded {} frames, expected {expected}",
            pcm.frame_count()
        )));
    }
    if vorbis && expected.is_some_and(|expected| raw_frames > expected.saturating_add(8192)) {
        return Err(Error::InvalidSource(
            "Vorbis padding exceeds one maximum block",
        ));
    }
    Ok(pcm)
}

fn frame_count(stream: &Stream, ticks: u64) -> Result<u64, Error> {
    let Some(time_base) = stream.parameters.time_base else {
        return Ok(ticks);
    };
    if time_base.denom == 0 {
        return Err(Error::InvalidSource("zero compressed time base"));
    }
    let frames =
        u128::from(ticks) * u128::from(time_base.numer) * u128::from(stream.metadata.sample_rate)
            / u128::from(time_base.denom);
    u64::try_from(frames).map_err(|_| Error::InvalidSource("compressed duration overflow"))
}

fn check_output(metadata: Metadata, limits: Limits) -> Result<(), Error> {
    let bytes = metadata
        .frame_count
        .checked_mul(u64::from(metadata.block_align()))
        .ok_or(Error::InvalidSource("declared PCM length overflow"))?;
    check_size(
        "PCM bytes",
        bytes,
        limits.pcm_bytes.min(audio::MAX_PCM_BYTES),
    )
}

pub(super) fn check_size(resource: &'static str, actual: u64, maximum: u64) -> Result<(), Error> {
    if actual > maximum {
        return Err(audio::Error::Limit {
            resource,
            actual,
            maximum,
        }
        .into());
    }
    Ok(())
}

fn decode_error(error: DecodeError) -> Error {
    Error::Decode(error.to_string())
}

fn preflight(file: &mut File, length: u64) -> Result<bool, Error> {
    let mut start = 0;
    let mut metadata_bytes = 0;
    let mut tags = 0;
    loop {
        file.seek(SeekFrom::Start(start))?;
        let mut prefix = [0; 10];
        let available = length.saturating_sub(start).min(10) as usize;
        file.read_exact(&mut prefix[..available])?;
        if available < 3 || &prefix[..3] != b"ID3" {
            break;
        }
        tags += 1;
        check_size("metadata entries", tags, MAX_METADATA_ENTRIES)?;
        source_range(start, 10, length)?;
        if !(2..=4).contains(&prefix[3]) || prefix[4] == 255 {
            return Err(audio::Error::Malformed("ID3 version").into());
        }
        let size = syncsafe(&prefix[6..10])?;
        metadata_bytes += size;
        check_size("metadata bytes", metadata_bytes, MAX_METADATA_BYTES)?;
        let bytes = read_metadata(file, start + 10, size, length)?;
        validate_id3(prefix[3], prefix[5], bytes)?;
        start += 10 + size;
        if prefix[3] == 4 && prefix[5] & 16 != 0 {
            source_range(start, 10, length)?;
            start += 10;
        }
    }
    source_range(start, 4, length)?;
    file.seek(SeekFrom::Start(start))?;
    let mut magic = [0; 4];
    file.read_exact(&mut magic)?;
    let gapless = match &magic {
        b"fLaC" => {
            validate_flac(file, start + 4, length, metadata_bytes)?;
            true
        }
        b"OggS" => {
            validate_ogg(file, start, length)?;
            true
        }
        _ => validate_mp3_info(file, start, length)?,
    };
    file.seek(SeekFrom::Start(0))?;
    Ok(gapless)
}

fn source_range(offset: u64, needed: u64, end: u64) -> Result<(), Error> {
    if offset > end || needed > end.saturating_sub(offset) {
        return Err(audio::Error::Truncated {
            offset,
            needed,
            available: end.saturating_sub(offset),
        }
        .into());
    }
    Ok(())
}

fn read_metadata(file: &mut File, offset: u64, size: u64, end: u64) -> Result<Vec<u8>, Error> {
    source_range(offset, size, end)?;
    check_size("metadata bytes", size, MAX_METADATA_BYTES)?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(size as usize)
        .map_err(audio::Error::Allocation)?;
    bytes.resize(size as usize, 0);
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn take<'a>(bytes: &'a [u8], at: &mut usize, size: u64) -> Result<&'a [u8], Error> {
    source_range(*at as u64, size, bytes.len() as u64)?;
    let start = *at;
    *at += size as usize;
    Ok(&bytes[start..*at])
}
fn word32(bytes: &[u8], at: &mut usize, little: bool) -> Result<u32, Error> {
    let word = take(bytes, at, 4)?.try_into().unwrap();
    Ok(if little {
        u32::from_le_bytes(word)
    } else {
        u32::from_be_bytes(word)
    })
}
fn syncsafe(bytes: &[u8]) -> Result<u64, Error> {
    if bytes.iter().any(|byte| byte & 128 != 0) {
        return Err(audio::Error::Malformed("ID3 syncsafe length").into());
    }
    Ok(bytes
        .iter()
        .fold(0_u64, |value, byte| (value << 7) | u64::from(*byte)))
}

fn validate_id3(version: u8, flags: u8, mut bytes: Vec<u8>) -> Result<(), Error> {
    if flags & 128 != 0 && version < 4 {
        let mut write = 0;
        let mut previous_ff = false;
        for read in 0..bytes.len() {
            let byte = bytes[read];
            if !(previous_ff && byte == 0) {
                bytes[write] = byte;
                write += 1;
            }
            previous_ff = byte == 255;
        }
        bytes.truncate(write);
    }
    let mut at = 0;
    if version >= 3 && flags & 64 != 0 {
        let size = if version == 4 {
            syncsafe(take(&bytes, &mut at, 4)?)?
        } else {
            u64::from(word32(&bytes, &mut at, false)?) + 4
        };
        if size < 6 {
            return Err(audio::Error::Malformed("short ID3 extended header").into());
        }
        at = 0;
        take(&bytes, &mut at, size)?;
    }
    let mut entries = 0;
    let header_size = if version == 2 { 6 } else { 10 };
    while bytes.len().saturating_sub(at) >= header_size {
        if bytes[at] == 0 {
            break;
        }
        let header = take(&bytes, &mut at, header_size as u64)?;
        let size = match version {
            2 => u64::from(u32::from_be_bytes([0, header[3], header[4], header[5]])),
            3 => u64::from(u32::from_be_bytes(header[4..8].try_into().unwrap())),
            _ => syncsafe(&header[4..8])?,
        };
        take(&bytes, &mut at, size)?;
        entries += 1;
        check_size("metadata entries", entries, MAX_METADATA_ENTRIES)?;
    }
    Ok(())
}

fn validate_flac(file: &mut File, mut at: u64, length: u64, mut total: u64) -> Result<(), Error> {
    let mut blocks = 0;
    loop {
        source_range(at, 4, length)?;
        file.seek(SeekFrom::Start(at))?;
        let mut header = [0; 4];
        file.read_exact(&mut header)?;
        let size = u64::from(u32::from_be_bytes([0, header[1], header[2], header[3]]));
        source_range(at + 4, size, length)?;
        total += size;
        blocks += 1;
        check_size("metadata bytes", total, MAX_METADATA_BYTES)?;
        check_size("metadata entries", blocks, MAX_METADATA_ENTRIES)?;
        let kind = header[0] & 127;
        if matches!(kind, 2 | 4 | 5 | 6) {
            let bytes = read_metadata(file, at + 4, size, length)?;
            let mut cursor = 0;
            match kind {
                2 => {
                    take(&bytes, &mut cursor, 4)?;
                }
                4 => validate_comments(&bytes)?,
                5 => {
                    take(&bytes, &mut cursor, 395)?;
                    let tracks = u64::from(take(&bytes, &mut cursor, 1)?[0]);
                    for _ in 0..tracks {
                        take(&bytes, &mut cursor, 35)?;
                        let indices = u64::from(take(&bytes, &mut cursor, 1)?[0]);
                        take(&bytes, &mut cursor, indices * 12)?;
                    }
                }
                6 => validate_picture(&bytes)?,
                _ => unreachable!(),
            }
        } else if kind == 3 {
            if !size.is_multiple_of(18) {
                return Err(audio::Error::Malformed("FLAC seek table length").into());
            }
            check_size("metadata entries", size / 18, MAX_METADATA_ENTRIES)?;
        } else if kind == 0 && size != 34 {
            return Err(audio::Error::Malformed("FLAC streaminfo length").into());
        }
        at += 4 + size;
        if header[0] & 128 != 0 {
            return Ok(());
        }
    }
}

fn validate_comments(bytes: &[u8]) -> Result<(), Error> {
    let mut at = 0;
    let vendor = word32(bytes, &mut at, true)?;
    take(bytes, &mut at, u64::from(vendor))?;
    let count = u64::from(word32(bytes, &mut at, true)?);
    source_range(at as u64, count * 4, bytes.len() as u64)?;
    check_size("metadata entries", count, MAX_METADATA_ENTRIES)?;
    for _ in 0..count {
        let size = word32(bytes, &mut at, true)?;
        let field = take(bytes, &mut at, u64::from(size))?;
        if let Some(eq) = field.iter().position(|byte| *byte == b'=')
            && field[..eq].eq_ignore_ascii_case(b"METADATA_BLOCK_PICTURE")
        {
            let decoded = decode_base64(&field[eq + 1..])?;
            validate_picture(&decoded)?;
        }
    }
    Ok(())
}

fn validate_picture(bytes: &[u8]) -> Result<(), Error> {
    let mut at = 4;
    for _ in 0..2 {
        let size = word32(bytes, &mut at, false)?;
        take(bytes, &mut at, u64::from(size))?;
    }
    take(bytes, &mut at, 16)?;
    let size = word32(bytes, &mut at, false)?;
    take(bytes, &mut at, u64::from(size))?;
    Ok(())
}

fn decode_base64(encoded: &[u8]) -> Result<Vec<u8>, Error> {
    let mut decoded = Vec::new();
    decoded
        .try_reserve_exact(encoded.len() / 4 * 3)
        .map_err(audio::Error::Allocation)?;
    let mut value = 0_u32;
    let mut bits = 0;
    for byte in encoded {
        if *byte == b'=' {
            break;
        }
        let digit = match *byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err(audio::Error::Malformed("Vorbis picture base64").into()),
        };
        value = (value << 6) | u32::from(digit);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            decoded.push((value >> bits) as u8);
        }
    }
    Ok(decoded)
}

fn validate_mp3_info(file: &mut File, at: u64, length: u64) -> Result<bool, Error> {
    file.seek(SeekFrom::Start(at))?;
    let mut frame = [0; 2048];
    file.read_exact(&mut frame[..4])?;
    let version = (frame[1] >> 3) & 3;
    let rate_index = usize::from((frame[2] >> 2) & 3);
    let bitrate_index = usize::from(frame[2] >> 4);
    if frame[0] != 255
        || frame[1] & 224 != 224
        || version == 1
        || (frame[1] >> 1) & 3 != 1
        || rate_index == 3
        || bitrate_index == 0
        || bitrate_index == 15
    {
        return Err(
            audio::Error::Unsupported("expected FLAC, Ogg Vorbis or MPEG Layer III").into(),
        );
    }
    let rate = [44_100, 48_000, 32_000][rate_index]
        / if version == 3 {
            1
        } else if version == 2 {
            2
        } else {
            4
        };
    let rates = if version == 3 {
        [
            0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
        ]
    } else {
        [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160]
    };
    let size = (if version == 3 { 144 } else { 72 }) * rates[bitrate_index] * 1000 / rate
        + u32::from((frame[2] >> 1) & 1);
    source_range(at, u64::from(size), length)?;
    file.read_exact(&mut frame[4..size as usize])?;
    let mono = frame[3] >> 6 == 3;
    let side = if version == 3 {
        if mono { 17 } else { 32 }
    } else if mono {
        9
    } else {
        17
    };
    let offset = 4 + side;
    let data = &frame[..size as usize];
    if !matches!(data.get(offset..offset + 4), Some(b"Xing" | b"Info")) {
        return Ok(false);
    }
    let mut cursor = offset + 4;
    let flags = word32(data, &mut cursor, false)?;
    let frames = if flags & 1 != 0 {
        Some(word32(data, &mut cursor, false)?)
    } else {
        None
    };
    if flags & 2 != 0 {
        take(data, &mut cursor, 4)?;
    }
    if flags & 4 != 0 {
        take(data, &mut cursor, 100)?;
    }
    if flags & 8 != 0 {
        take(data, &mut cursor, 4)?;
    }
    if let Some(frames) = frames {
        let mut trim = 0;
        if data.len().saturating_sub(cursor) >= 24
            && matches!(&data[cursor..cursor + 4], b"LAME" | b"Lavf" | b"Lavc")
        {
            let packed =
                u32::from_be_bytes([0, data[cursor + 21], data[cursor + 22], data[cursor + 23]]);
            trim = (529 + (packed >> 12)) + (packed & 4095).saturating_sub(529);
        }
        let total = u64::from(frames) * if version == 3 { 1152 } else { 576 };
        if frames == 0 || total < u64::from(trim) {
            return Err(audio::Error::Malformed(
                "MP3 Xing frame count is smaller than encoder trimming",
            )
            .into());
        }
    }
    Ok(frames.is_some())
}

/// Check the bounded Ogg pages before allowing decoder EOF to mean success.
/// This also catches truncated pages whose incomplete packets a demuxer may
/// otherwise skip. Only one logical Vorbis stream is supported per rip.
fn validate_ogg(file: &mut File, start: u64, length: u64) -> Result<(), Error> {
    file.seek(SeekFrom::Start(start))?;
    let mut position = start;
    let mut serial = None;
    let mut sequence = 0_u32;
    let mut ended = false;
    let mut continuation = false;
    let mut body = [0; 65_025];
    let mut packet = Vec::new();
    let mut packet_number = 0_u64;
    let mut packet_bytes = 0_u64;
    let mut header_bytes = 0_u64;
    while position < length {
        let mut header = [0; 27];
        file.read_exact(&mut header)?;
        if &header[..4] != b"OggS" || header[4] != 0 || header[5] & !7 != 0 || ended {
            return Err(Error::InvalidSource(
                "invalid Ogg page header or data after EOS",
            ));
        }
        let page_serial = u32::from_le_bytes(header[14..18].try_into().unwrap());
        let page_sequence = u32::from_le_bytes(header[18..22].try_into().unwrap());
        if serial.is_none() {
            if header[5] & 2 == 0 || page_sequence != 0 {
                return Err(Error::InvalidSource("Ogg stream has no BOS page"));
            }
            serial = Some(page_serial);
        } else if serial != Some(page_serial) || header[5] & 2 != 0 {
            return Err(Error::InvalidSource(
                "multiple logical Ogg streams are unsupported",
            ));
        }
        if page_sequence != sequence || (header[5] & 1 != 0) != continuation {
            return Err(Error::InvalidSource(
                "Ogg page sequence or continuation mismatch",
            ));
        }
        sequence = sequence.wrapping_add(1);
        let mut lacing = [0; 255];
        let segments = usize::from(header[26]);
        file.read_exact(&mut lacing[..segments])?;
        let body_length: usize = lacing[..segments]
            .iter()
            .map(|value| usize::from(*value))
            .sum();
        file.read_exact(&mut body[..body_length])?;
        let expected = u32::from_le_bytes(header[22..26].try_into().unwrap());
        header[22..26].fill(0);
        let mut crc = 0_u32;
        for byte in header
            .iter()
            .chain(lacing[..segments].iter())
            .chain(body[..body_length].iter())
        {
            crc ^= u32::from(*byte) << 24;
            for _ in 0..8 {
                crc = if crc & 0x8000_0000 != 0 {
                    (crc << 1) ^ 0x04c1_1db7
                } else {
                    crc << 1
                };
            }
        }
        if crc != expected {
            return Err(Error::InvalidSource("Ogg page CRC mismatch"));
        }
        let mut body_at = 0;
        for segment in &lacing[..segments] {
            let count = usize::from(*segment);
            packet_bytes += count as u64;
            let maximum = if packet_number < 3 {
                MAX_METADATA_BYTES
            } else {
                MAX_PACKET_PCM_BYTES
            };
            check_size("Ogg packet bytes", packet_bytes, maximum)?;
            if packet_number < 3 {
                header_bytes += count as u64;
                check_size("metadata bytes", header_bytes, MAX_METADATA_BYTES)?;
                packet
                    .try_reserve_exact(count)
                    .map_err(audio::Error::Allocation)?;
                packet.extend_from_slice(&body[body_at..body_at + count]);
            }
            body_at += count;
            if *segment < 255 {
                if packet_number < 3 {
                    let expected = [1, 3, 5][packet_number as usize];
                    if packet.len() < 7 || packet[0] != expected || &packet[1..7] != b"vorbis" {
                        return Err(audio::Error::Unsupported(
                            "only Vorbis logical streams are supported in Ogg music",
                        )
                        .into());
                    }
                    if packet_number == 1 {
                        validate_comments(&packet[7..])?;
                    }
                    packet.clear();
                }
                packet_number += 1;
                packet_bytes = 0;
            }
        }
        if segments > 0 {
            continuation = lacing[segments - 1] == 255;
        }
        ended = header[5] & 4 != 0;
        if ended && continuation {
            return Err(Error::InvalidSource("Ogg EOS contains a partial packet"));
        }
        position = file.stream_position()?;
    }
    if !ended {
        return Err(Error::InvalidSource("Ogg stream has no EOS page"));
    }
    Ok(())
}
