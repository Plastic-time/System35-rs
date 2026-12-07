//! Silent source loading and a stable audio trace shared by the CLI hosts.

use std::collections::BTreeSet;
#[cfg(feature = "testing")]
use std::fs::File;
use std::path::Path;
use std::sync::{Arc, Mutex};

use system35_core::ald::ArchiveSet;
use system35_core::audio::{self, Pcm};
use system35_core::vm::audio::{Action, Source, SourceInfo, Trace};
use system35_host::audio_runtime::{AudioRuntime, check_playable};
#[cfg(feature = "desktop")]
use system35_host::audio_runtime::{OutputSink, Snapshot};
use system35_host::music::{Discovery, MusicLibrary, shown};

pub(super) struct Assets {
    resources: Arc<Mutex<Resources>>,
    live: Option<AudioRuntime>,
    pub trace: bool,
}

struct Resources {
    effects: Option<ArchiveSet<crate::files::GameFile>>,
    music: Discovery,
    /// Tracks of the player's own music already reported as unusable.
    unusable: BTreeSet<u16>,
}

impl Assets {
    /// An output failure (an unplugged device, a failed worker) ends live
    /// playback once; the game continues silently, as without a sound card.
    fn output<T>(&mut self, result: std::io::Result<T>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(error) => {
                eprintln!("notice: audio output stopped: {error}");
                self.live = None;
                None
            }
        }
    }
    #[cfg(feature = "desktop")]
    pub fn pump(&mut self, milliseconds: u64) {
        if let Some(runtime) = &mut self.live {
            let result = runtime.pump(milliseconds);
            self.output(result);
        }
    }
    #[cfg(feature = "desktop")]
    pub fn prepare(&mut self, trace: &Trace) {
        if let Some(runtime) = &mut self.live {
            let result = runtime.prepare(*trace);
            self.output(result);
        }
    }
    pub fn open(
        game: &crate::files::GameFiles,
        music: Option<&Path>,
        trace: bool,
    ) -> crate::Result<Self> {
        let effects = crate::input::optional_game_set(game, b'W')?;
        let music = match MusicLibrary::discover(game.directory(), music.or_else(|| game.music())) {
            // An automatic disc choice keeps the music search's silent fallback.
            Err(error) if music.is_none() && game.music().is_some() => Discovery {
                library: None,
                searched: vec![game.directory().to_owned()],
                notices: vec![format!(
                    "music in the selected game cue is unusable and stays silent: {error}"
                )],
            },
            result => result?,
        };
        for notice in &music.notices {
            eprintln!("notice: {notice}");
        }
        if effects.is_none() {
            eprintln!("notice: no sound effect archive (*WA.ALD) found; effects are silent");
        }
        if music.library.is_none() {
            eprintln!(
                "notice: no music found; searched {}; expected a .cue with .img/.bin or numbered WAV/FLAC/Ogg/MP3 tracks",
                music
                    .searched
                    .iter()
                    .map(|path| shown(path))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        Ok(Self {
            resources: Arc::new(Mutex::new(Resources {
                effects,
                music,
                unusable: BTreeSet::new(),
            })),
            live: None,
            trace,
        })
    }

    pub fn source(&mut self, source: Source) -> crate::Result<Option<SourceInfo>> {
        self.resources
            .lock()
            .map_err(|_| std::io::Error::other("audio source lock poisoned"))?
            .source(source)
    }

    #[cfg(feature = "desktop")]
    pub fn start(&mut self, sink: Box<dyn OutputSink>) -> std::io::Result<()> {
        let resources = Arc::clone(&self.resources);
        self.live = Some(AudioRuntime::start(
            sink,
            Box::new(move |source| {
                resources
                    .lock()
                    .map_err(|_| std::io::Error::other("audio source lock poisoned"))?
                    .pcm(source)
                    .map_err(|error| std::io::Error::other(error.to_string()))
            }),
        )?);
        Ok(())
    }

    /// `None` means no live output; the VM then keeps its own clock.
    #[cfg(feature = "desktop")]
    pub fn status(&mut self) -> Option<Snapshot> {
        let runtime = self.live.as_mut()?;
        let result = runtime.flush().and_then(|()| runtime.snapshot());
        self.output(result)
    }

    pub fn event(&mut self, trace: &Trace) {
        if self.trace {
            report(trace);
        }
        if !matches!(trace.action, Action::End | Action::Repeat)
            && let Some(runtime) = &mut self.live
        {
            let result = runtime.submit(*trace).and_then(|()| runtime.flush());
            self.output(result);
        }
    }
}

impl Resources {
    fn source(&mut self, source: Source) -> crate::Result<Option<SourceInfo>> {
        let metadata = match source {
            Source::Cd(track) => {
                let Some(music) = &self.music.library else {
                    return Ok(None);
                };
                let metadata = match music.track_metadata(track) {
                    Ok(metadata) => metadata,
                    Err(system35_host::music::Error::Audio(
                        audio::Error::MissingTrack(_) | audio::Error::DataTrack(_),
                    )) => return Ok(None),
                    Err(error) => {
                        self.unusable(track, &error);
                        return Ok(None);
                    }
                };
                if let Err(error) = check_playable(metadata) {
                    self.unusable(track, &error);
                    return Ok(None);
                }
                metadata
            }
            _ => {
                let Some(pcm) = self.pcm(source)? else {
                    return Ok(None);
                };
                // Effects are game data: an unplayable one is reported at its
                // command, like a malformed one.
                check_playable(pcm.metadata())?;
                pcm.metadata()
            }
        };
        Ok(Some(SourceInfo {
            sample_rate: metadata.sample_rate,
            channels: metadata.channels,
            bits_per_sample: metadata.bits_per_sample,
            frames: metadata.frame_count,
        }))
    }

    pub fn pcm(&mut self, source: Source) -> crate::Result<Option<Pcm>> {
        match source {
            Source::Effect(entry) => self.effect(entry),
            Source::Stereo(left, right) => {
                let Some(left) = self.effect(left)? else {
                    return Ok(None);
                };
                let Some(right) = self.effect(right)? else {
                    return Ok(None);
                };
                Ok(Some(audio::stereo(&left, &right)?))
            }
            Source::Cd(track) => {
                let Some(music) = &self.music.library else {
                    return Ok(None);
                };
                match music.decode_track(track) {
                    Ok(pcm) => Ok(Some(pcm)),
                    Err(system35_host::music::Error::Audio(
                        audio::Error::MissingTrack(_) | audio::Error::DataTrack(_),
                    )) => Ok(None),
                    Err(error) => {
                        self.unusable(track, &error);
                        Ok(None)
                    }
                }
            }
        }
    }

    /// The player's own music is outside the game's data: a track that cannot
    /// be read or decoded is silent, like a damaged CD track.
    fn unusable(&mut self, track: u16, error: &dyn std::fmt::Display) {
        if self.unusable.insert(track) {
            eprintln!("notice: music track {track} is unusable and stays silent: {error}");
        }
    }

    fn effect(&mut self, id: u16) -> crate::Result<Option<Pcm>> {
        let Some(archives) = &mut self.effects else {
            return Ok(None);
        };
        let Some(link) = id.checked_sub(1) else {
            return Ok(None);
        };
        let Some(index) = archives
            .entries()
            .position(|entry| entry.link.index == usize::from(link))
        else {
            return Ok(None);
        };
        let size = u64::from(archives.entry(index).ok_or("sound entry disappeared")?.size);
        if size > audio::MAX_SOURCE_BYTES {
            return Err(audio::Error::Limit {
                resource: "effect bytes",
                actual: size,
                maximum: audio::MAX_SOURCE_BYTES,
            }
            .into());
        }
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(usize::try_from(size)?)?;
        archives.write_entry(index, &mut bytes)?;
        Ok(Some(audio::wav::decode(&bytes)?))
    }
}

fn report(trace: &Trace) {
    let action = match trace.action {
        Action::Play => "play",
        Action::Stop => "stop",
        Action::Preload => "preload",
        Action::Repeat => "repeat",
        Action::End => "end",
        Action::Query => "query",
        Action::Configure => "configure",
        Action::Volume => "volume",
        Action::Fade => "fade",
        Action::Stored => "stored",
    };
    let source = match trace.source {
        Some(Source::Effect(id)) => format!("effect:{id}"),
        Some(Source::Stereo(left, right)) => format!("stereo:{left},{right}"),
        Some(Source::Cd(track)) => format!("cd:{track}"),
        None => "none".to_owned(),
    };
    eprintln!(
        "audio\t{}\t{:08x}\t{}\taction={action}\tsource={source}\tloop={}\tvolume={},{}\tmovie-volume={}\tfade-ms={}\ttime-ms={}\tavailable={}",
        trace.location.page,
        trace.location.offset,
        trace.command,
        trace.repeats,
        trace.volume[0],
        trace.volume[1],
        trace.movie_volume,
        trace.fade_ms,
        trace.milliseconds,
        u8::from(trace.available)
    );
}

#[cfg(feature = "testing")]
pub(super) mod capture {
    use super::*;
    use std::io::Write;
    use std::path::PathBuf;
    use std::time::Instant;

    /// The testing build never opens a sound device, even without an output path.
    pub struct Sink {
        directory: Option<PathBuf>,
        events: Option<File>,
        submissions: Option<File>,
        effect_writes: Option<File>,
        mixed: Option<File>,
        started: Instant,
        queued_since: Instant,
        written: u64,
        serial: u64,
        /// A `fail-writes` file in the capture directory makes every write
        /// fail, like a device removed during play.
        fail_writes: bool,
        capture_music: bool,
    }

    impl Sink {
        pub fn new(directory: Option<PathBuf>) -> std::io::Result<Self> {
            let open = |name: &str| -> std::io::Result<Option<File>> {
                directory
                    .as_ref()
                    .map(|path| File::create(path.join(name)))
                    .transpose()
            };
            if let Some(directory) = &directory {
                std::fs::create_dir_all(directory)?;
            }
            let mut sink = Self {
                capture_music: std::env::var_os("SYSTEM35_AUDIO_CAPTURE_MUSIC").is_some(),
                fail_writes: directory
                    .as_ref()
                    .is_some_and(|path| path.join("fail-writes").exists()),
                events: open("events.tsv")?,
                submissions: open("submissions.tsv")?,
                effect_writes: open("effect-writes.tsv")?,
                mixed: open("mixed-s16le-44100-stereo.pcm")?,
                directory,
                started: Instant::now(),
                queued_since: Instant::now(),
                written: 0,
                serial: 0,
            };
            if let Some(file) = &mut sink.events {
                writeln!(
                    file,
                    "wall_ms\tpage\toffset\tcommand\taction\tsource\tvirtual_ms\trepeats\tfade_ms"
                )?;
            }
            if let Some(file) = &mut sink.submissions {
                writeln!(
                    file,
                    "serial\twall_ms\tpage\toffset\tcommand\tsource\trepeats\trate\tchannels\tbits\tbytes\tfile"
                )?;
            }
            if let Some(file) = &mut sink.effect_writes {
                writeln!(file, "serial\twall_ms\tvirtual_ms\taccepted")?;
            }
            Ok(sink)
        }
    }

    impl OutputSink for Sink {
        fn effect_write_result(&mut self, event: &Trace, accepted: bool) -> std::io::Result<()> {
            if let Some(file) = &mut self.effect_writes {
                writeln!(
                    file,
                    "{}\t{}\t{}\t{}",
                    self.serial,
                    self.started.elapsed().as_millis(),
                    event.milliseconds,
                    u8::from(accepted)
                )?;
                file.flush()?;
            }
            Ok(())
        }
        fn write(&mut self, frames: &[[i16; 2]]) -> std::io::Result<()> {
            if self.fail_writes {
                return Err(std::io::Error::other("injected device failure"));
            }
            if self.queued_frames()? == 0 {
                self.queued_since = Instant::now();
                self.written = 0;
            }
            if let Some(file) = &mut self.mixed {
                let mut bytes = Vec::with_capacity(frames.len() * 4);
                for frame in frames {
                    bytes.extend(frame[0].to_le_bytes());
                    bytes.extend(frame[1].to_le_bytes());
                }
                file.write_all(&bytes)?;
            }
            self.written += frames.len() as u64;
            Ok(())
        }
        fn queued_frames(&mut self) -> std::io::Result<u64> {
            let played = (self.queued_since.elapsed().as_nanos() * 44100 / 1_000_000_000)
                .min(u128::from(u64::MAX)) as u64;
            Ok(self.written.saturating_sub(played))
        }
        fn reset(&mut self) -> std::io::Result<()> {
            self.written = 0;
            self.queued_since = Instant::now();
            Ok(())
        }
        fn source(&mut self, event: &Trace, pcm: &Pcm) -> std::io::Result<()> {
            self.serial += 1;
            let filename = format!("source-{:05}.pcm", self.serial);
            // Music is identified by its track and metadata; effect buffers are
            // saved before conversion for comparison with waveOutWrite.
            if (!matches!(event.source, Some(Source::Cd(_))) || self.capture_music)
                && let Some(directory) = &self.directory
            {
                std::fs::write(directory.join(&filename), &pcm.data)?;
            }
            if let Some(file) = &mut self.submissions {
                writeln!(
                    file,
                    "{}\t{}\t{}\t{:08x}\t{}\t{:?}\t{}\t{}\t{}\t{}\t{}\t{}",
                    self.serial,
                    self.started.elapsed().as_millis(),
                    event.location.page,
                    event.location.offset,
                    event.command,
                    event.source,
                    event.repeats,
                    pcm.sample_rate,
                    pcm.channels,
                    pcm.bits_per_sample,
                    pcm.data.len(),
                    filename
                )?;
                file.flush()?;
            }
            Ok(())
        }
        fn event(&mut self, event: &Trace) -> std::io::Result<()> {
            if let Some(file) = &mut self.events {
                writeln!(
                    file,
                    "{}\t{}\t{:08x}\t{}\t{:?}\t{:?}\t{}\t{}\t{}",
                    self.started.elapsed().as_millis(),
                    event.location.page,
                    event.location.offset,
                    event.command,
                    event.action,
                    event.source,
                    event.milliseconds,
                    event.repeats,
                    event.fade_ms
                )?;
                file.flush()?;
            }
            Ok(())
        }
    }
}
