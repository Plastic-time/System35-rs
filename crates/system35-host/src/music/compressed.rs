//! Compressed music is converted to interleaved signed 16-bit LE PCM.

use super::{Error, Limits};
use std::fs::File;
use std::io::{Read, Seek};
use std::path::Path;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_VORBIS, CodecParameters, DecoderOptions};
use symphonia::core::errors::Error as DecodeError;
use symphonia::core::formats::{FormatOptions, FormatReader};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::{Limit, MetadataOptions};
use symphonia::core::probe::Hint;
use system35_core::audio::{self, Metadata, Pcm};

const MAX_PACKET_PCM_BYTES: u64 = 2 * 1024 * 1024;

struct Stream {
    format: Box<dyn FormatReader>,
    id: u32,
    parameters: CodecParameters,
    metadata: Metadata,
}

fn open(path: &Path, limits: Limits) -> Result<Stream, Error> {
    let file = File::open(path)?;
    check_size(
        "source bytes",
        file.metadata()?.len(),
        limits.source_bytes.min(audio::MAX_SOURCE_BYTES),
    )?;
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
                enable_gapless: true,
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
    if parameters.codec == CODEC_TYPE_VORBIS {
        validate_ogg(path)?;
    }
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
    let mut stream = Stream {
        format: result.format,
        id,
        parameters,
        metadata,
    };
    if let Some(frames) = stream.parameters.n_frames {
        stream.metadata.frame_count = frame_count(&stream, frames)?;
    }
    check_output(stream.metadata, limits)?;
    Ok(stream)
}

pub(super) fn metadata(path: &Path, limits: Limits) -> Result<Metadata, Error> {
    let mut stream = open(path, limits)?;
    if stream.parameters.n_frames.is_some() {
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
        .parameters
        .n_frames
        .map(|_| stream.metadata.frame_count);
    let vorbis = stream.parameters.codec == CODEC_TYPE_VORBIS;
    let mut decoder = symphonia::default::get_codecs()
        .make(&stream.parameters, &DecoderOptions { verify: true })
        .map_err(decode_error)?;
    let mut data = Vec::new();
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
        data.try_reserve_exact(additional as usize)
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

/// Check the bounded Ogg pages before allowing decoder EOF to mean success.
/// This also catches truncated pages whose incomplete packets a demuxer may
/// otherwise skip. Only one logical Vorbis stream is supported per rip.
fn validate_ogg(path: &Path) -> Result<(), Error> {
    let mut file = File::open(path)?;
    let length = file.metadata()?.len();
    let mut position = 0_u64;
    let mut serial = None;
    let mut sequence = 0_u32;
    let mut ended = false;
    let mut continuation = false;
    let mut body = [0; 65_025];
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
