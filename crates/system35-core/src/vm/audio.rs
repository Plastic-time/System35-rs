//! CD commands and one waveOut voice, driven by the host's clock.

use super::{ErrorKind, Host, Location, Vm, reference};
use crate::audio::completion::{DoneAction, EffectCompletionState};
use crate::sco::{Opcode, Operand};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Effect(u16),
    Stereo(u16, u16),
    /// Physical CD track number. Scenario music zero means stop.
    Cd(u16),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceInfo {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub frames: u64,
}

/// `0x41460A` scales with wrapping DWORD multiplication and swaps channels.
/// At or after the deadline the original restores its stored volume.
pub fn fade_volume(volume: [u16; 2], duration_ms: u32, elapsed_ms: u32) -> [u16; 2] {
    if elapsed_ms >= duration_ms {
        return volume;
    }
    let remaining = duration_ms - elapsed_ms;
    [volume[1], volume[0]]
        .map(|channel| (remaining.wrapping_mul(u32::from(channel)) / duration_ms) as u16)
}

impl SourceInfo {
    pub fn duration_ms(self) -> u64 {
        if self.sample_rate == 0 {
            0
        } else {
            self.frames
                .saturating_mul(1000)
                .div_ceil(u64::from(self.sample_rate))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub channels: u16,
    /// Native SO bits: bit 0 volume, bit 1 independent left/right volume.
    pub volume: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MusicStatus {
    pub physical_track: u16,
    pub position_75hz: u64,
    /// None is infinite; positive values include the current play.
    pub remaining_repeats: Option<u16>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LiveStatus {
    pub music: Option<MusicStatus>,
    pub effect_elapsed_ms: Option<u64>,
}

impl Default for Capabilities {
    fn default() -> Self {
        Self {
            channels: 2,
            volume: 3,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Play,
    Stop,
    Preload,
    Repeat,
    End,
    Query,
    Configure,
    Volume,
    Fade,
    Stored,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trace {
    pub location: Location,
    pub command: Opcode,
    pub action: Action,
    pub source: Option<Source>,
    pub milliseconds: u64,
    /// Zero is infinite; positive values include the current play.
    pub repeats: u16,
    pub volume: [u16; 2],
    pub fade_ms: u32,
    pub available: bool,
    /// The stored-only MV word, separate from waveOut's left/right gain.
    pub movie_volume: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Voice {
    pub source: Source,
    pub info: SourceInfo,
    pub started_ms: u64,
    pub repeats: u16,
    origin: Location,
    command: Opcode,
}

/// State changed by scenario commands. It does not own a device or PCM storage.
#[derive(Debug)]
pub struct State {
    pub music: u16,
    /// -1 is the native infinite-loop marker.
    pub music_repeats: i32,
    pub music_voice: Option<Voice>,
    pub effect_voice: Option<Voice>,
    pub volume: [u16; 2],
    pub volume_set: bool,
    pub movie_volume: u16,
    pub cache_kib: u16,
    pub stereo_kib: u16,
    pub cache_slots: u16,
    milliseconds: u64,
    last_tick: Option<u32>,
    live_clock: bool,
    effect_completion: EffectCompletionState,
    effect_device_open: bool,
    effect_played_frames: u64,
}

impl Default for State {
    fn default() -> Self {
        Self {
            music: 0,
            music_repeats: -1,
            music_voice: None,
            effect_voice: None,
            volume: [u16::MAX; 2],
            volume_set: false,
            movie_volume: 0,
            cache_kib: 0,
            stereo_kib: 0,
            cache_slots: 0,
            milliseconds: 0,
            last_tick: None,
            live_clock: false,
            effect_completion: EffectCompletionState::default(),
            effect_device_open: false,
            effect_played_frames: 0,
        }
    }
}

impl State {
    fn prepare(
        &self,
        host: &mut impl Host,
        location: Location,
        command: Opcode,
        source: Source,
        repeats: u16,
    ) -> Result<(), ErrorKind> {
        host.audio_prepare(&Trace {
            location,
            command,
            action: Action::Play,
            source: Some(source),
            milliseconds: self.milliseconds,
            repeats,
            volume: self.volume,
            fade_ms: 0,
            available: false,
            movie_volume: self.movie_volume,
        })
    }
    pub fn milliseconds(&self) -> u64 {
        self.milliseconds
    }

    fn clock_target(&mut self, host: &impl Host) -> u64 {
        let tick = host.ticks();
        let delta = self
            .last_tick
            .replace(tick)
            .map_or(0, |old| tick.wrapping_sub(old));
        self.milliseconds.saturating_add(u64::from(delta))
    }

    pub(super) fn synchronize(&mut self, host: &mut impl Host) -> Result<(), ErrorKind> {
        let now = self.clock_target(host);
        self.advance_to(host, now)
    }

    fn advance_to(&mut self, host: &mut impl Host, now: u64) -> Result<(), ErrorKind> {
        self.milliseconds = now;
        if self.live_clock {
            return Ok(());
        }
        self.advance_music(host, now)?;
        if let Some(voice) = self.effect_voice
            && self.effect_completion.header_in_queue()
            && now.saturating_sub(voice.started_ms) >= voice.info.duration_ms()
        {
            self.effect_completion
                .returned()
                .map_err(completion_error)?;
            self.effect_played_frames = self.effect_played_frames.saturating_add(voice.info.frames);
        }
        Ok(())
    }

    fn advance_music(&mut self, host: &mut impl Host, now: u64) -> Result<(), ErrorKind> {
        let Some(mut voice) = self.music_voice else {
            return Ok(());
        };
        let duration = voice.info.duration_ms();
        if duration == 0 {
            return Ok(());
        }
        let finished = now.saturating_sub(voice.started_ms) / duration;
        let limit = self.music_repeats;
        let completed = if limit >= 0 {
            finished.min(limit as u64)
        } else {
            finished
        };
        if completed > 65536 {
            return Err(ErrorKind::Bounds("audio notification burst"));
        }
        for cycle in 1..=completed {
            let ended = limit >= 0 && cycle == limit as u64;
            host.audio_trace(&Trace {
                location: voice.origin,
                command: voice.command,
                action: if ended { Action::End } else { Action::Repeat },
                source: Some(voice.source),
                milliseconds: voice
                    .started_ms
                    .saturating_add(duration.saturating_mul(cycle)),
                repeats: if limit < 0 {
                    0
                } else {
                    (limit as u64 - cycle) as u16
                },
                volume: self.volume,
                fade_ms: 0,
                available: true,
                movie_volume: self.movie_volume,
            });
        }
        if limit >= 0 && completed == limit as u64 {
            self.music_voice = None;
            self.music = 0;
            self.music_repeats = -1;
        } else {
            voice.started_ms = voice
                .started_ms
                .saturating_add(duration.saturating_mul(completed));
            if limit >= 0 {
                self.music_repeats -= completed as i32;
            }
            self.music_voice = Some(voice);
        }
        Ok(())
    }

    fn stop_effect(&mut self) -> Result<(), ErrorKind> {
        if self.effect_device_open {
            self.effect_completion.reset().map_err(completion_error)?;
            self.effect_completion
                .enqueue_closed()
                .map_err(completion_error)?;
            self.effect_device_open = false;
        }
        self.effect_completion.close();
        self.effect_voice = None;
        Ok(())
    }

    pub(super) fn pump_effect(&mut self, host: &mut impl Host) -> Result<(), ErrorKind> {
        if self.live_clock {
            return Ok(());
        }
        let action = self.effect_completion.dispatch_one();
        if action == DoneAction::Ignore {
            return Ok(());
        }
        let Some(mut voice) = self.effect_voice else {
            return Err(ErrorKind::HostUnavailable("effect playback metadata"));
        };
        let repeats = if self.effect_completion.infinite() {
            0
        } else {
            self.effect_completion.remaining() as u16
        };
        let mut written = true;
        match action {
            DoneAction::ResetClose => self.stop_effect()?,
            DoneAction::TryWrite => {
                // A busy header is not automatically retried by this software device.
                let accepted = !self.effect_completion.header_in_queue();
                written = accepted;
                self.effect_completion.write_result(accepted);
                if accepted {
                    voice.started_ms = self.milliseconds;
                }
                voice.repeats = repeats;
                self.effect_voice = Some(voice);
            }
            DoneAction::Ignore => return Ok(()),
        }
        host.audio_trace(&Trace {
            location: voice.origin,
            command: voice.command,
            action: if action == DoneAction::ResetClose {
                Action::End
            } else {
                Action::Repeat
            },
            source: Some(voice.source),
            milliseconds: self.milliseconds,
            repeats,
            volume: self.volume,
            fade_ms: 0,
            // A rejected rewrite is traced as a repeat that wrote nothing.
            available: written,
            movie_volume: self.movie_volume,
        });
        Ok(())
    }

    /// The silent virtual host models a millisecond message pump during waits.
    /// Live hosts dispatch through their own input and wait implementations.
    pub(super) fn waited(&mut self, host: &mut impl Host) -> Result<(), ErrorKind> {
        let target = self.clock_target(host);
        if self.live_clock {
            self.milliseconds = target;
            return Ok(());
        }
        let mut dispatched = 0;
        while self.milliseconds < target {
            self.advance_to(host, self.milliseconds)?;
            if self.effect_completion.pending_messages() != 0 {
                if dispatched == 65536 {
                    return Err(ErrorKind::Bounds("audio notification burst"));
                }
                self.pump_effect(host)?;
                dispatched += 1;
            }
            let next = if self.effect_completion.pending_messages() != 0 {
                self.milliseconds.saturating_add(1)
            } else if self.effect_completion.header_in_queue() {
                self.effect_voice.map_or(target, |v| {
                    v.started_ms.saturating_add(v.info.duration_ms())
                })
            } else {
                target
            };
            self.advance_to(
                host,
                next.min(target).max(self.milliseconds.saturating_add(1)),
            )?;
        }
        Ok(())
    }

    fn effect_elapsed(&self) -> Option<u64> {
        if !self.effect_completion.logical_active() {
            return None;
        }
        let voice = self.effect_voice?;
        let current = if self.effect_completion.header_in_queue() {
            (u128::from(self.milliseconds.saturating_sub(voice.started_ms))
                * u128::from(voice.info.sample_rate)
                / 1000)
                .min(u128::from(voice.info.frames)) as u64
        } else {
            0
        };
        Some(
            ((u128::from(self.effect_played_frames.saturating_add(current)) * 1000)
                / u128::from(voice.info.sample_rate))
            .min(u128::from(u64::MAX)) as u64,
        )
    }

    fn trace(
        &self,
        host: &mut impl Host,
        location: Location,
        command: Opcode,
        action: Action,
        source: Option<Source>,
        status: (u32, bool),
    ) {
        let (fade_ms, available) = status;
        let repeats = match command.bytes() {
            b"SS" | b"SL" | b"SF" | b"SR" | b"SC" => self.music_repeats.max(0) as u16,
            _ => self.effect_voice.map_or(0, |voice| voice.repeats),
        };
        host.audio_trace(&Trace {
            location,
            command,
            action,
            source,
            milliseconds: self.milliseconds,
            repeats,
            volume: self.volume,
            fade_ms,
            available,
            movie_volume: self.movie_volume,
        });
    }
}

impl Vm {
    pub(super) fn audio_command(
        &mut self,
        host: &mut impl Host,
        opcode: Opcode,
        operands: &[Operand<'_>],
    ) -> Result<bool, ErrorKind> {
        self.audio.synchronize(host)?;
        let location = self.trace.ok_or(ErrorKind::Operand)?.location;
        let mut values = [0; 8];
        for (index, operand) in operands.iter().enumerate() {
            *values.get_mut(index).ok_or(ErrorKind::Operand)? = match operand {
                Operand::Variable(reference) => reference.index,
                _ => self.value(operands, index)?,
            };
        }
        host.command(opcode, &values[..operands.len()], None);
        let live = host.audio_status()?;
        self.audio.live_clock = live.is_some();
        if let Some(status) = live {
            if let Some(music) = status.music {
                self.audio.music_repeats = music.remaining_repeats.map_or(-1, i32::from);
                if let Some(voice) = &mut self.audio.music_voice {
                    voice.repeats = music.remaining_repeats.unwrap_or(0);
                }
            } else if self.audio.music_voice.is_some() {
                self.audio.music = 0;
                self.audio.music_repeats = -1;
                self.audio.music_voice = None;
            }
            if status.effect_elapsed_ms.is_none() {
                self.audio.effect_voice = None;
            }
        }
        let source;
        let mut action = Action::Configure;
        let mut available = true;
        let mut fade_ms = 0;
        match opcode.bytes() {
            b"SS" => {
                let music = values[0];
                source = (music != 0).then_some(Source::Cd(((u32::from(music) + 1) & 255) as u16));
                if music == self.audio.music {
                    action = Action::Stored;
                    available = live.map_or(self.audio.music_voice.is_some(), |status| {
                        status.music.is_some()
                    });
                } else {
                    self.audio.music_voice = None;
                    self.audio.music = music;
                    if music == 0 {
                        action = Action::Stop;
                    } else {
                        let source = source.ok_or(ErrorKind::Bounds("CD track number"))?;
                        self.audio.prepare(
                            host,
                            location,
                            opcode,
                            source,
                            self.audio.music_repeats.max(0) as u16,
                        )?;
                        let info = host.audio_source(source)?;
                        available = info.is_some();
                        action = Action::Play;
                        self.audio.music_voice = info.map(|info| Voice {
                            source,
                            info,
                            started_ms: self.audio.milliseconds,
                            repeats: self.audio.music_repeats.max(0) as u16,
                            origin: location,
                            command: opcode,
                        });
                    }
                }
            }
            b"SP" | b"SQ" | b"SM" => {
                if self.audio.cache_kib == 0 {
                    self.audio.cache_kib = 500;
                }
                if self.audio.cache_slots == 0 {
                    self.audio.cache_slots = 256;
                }
                if opcode.bytes() == b"SQ" && self.audio.stereo_kib == 0 {
                    self.audio.stereo_kib = 500;
                }
                let selected = if opcode.bytes() == b"SQ" {
                    Source::Stereo(values[0], values[1])
                } else {
                    Source::Effect(values[0])
                };
                source = Some(selected);
                if opcode.bytes() != b"SM" {
                    if !self.audio.live_clock {
                        self.audio.stop_effect()?;
                    }
                    self.audio.prepare(
                        host,
                        location,
                        opcode,
                        selected,
                        values[if opcode.bytes() == b"SQ" { 2 } else { 1 }],
                    )?;
                }
                let info = host.audio_source(selected)?;
                available = info.is_some();
                if opcode.bytes() == b"SM" {
                    action = Action::Preload;
                } else {
                    action = Action::Play;
                    let repeats = values[if opcode.bytes() == b"SQ" { 2 } else { 1 }];
                    if !self.audio.live_clock
                        && let Some(info) = info
                    {
                        if info.sample_rate == 0 || info.frames == 0 {
                            return Err(ErrorKind::Bounds("effect source frames or rate"));
                        }
                        // The native wait for CLOSE gives up after 3000 ms and
                        // plays anyway, so its outcome never gates the play. The
                        // headless device always has CLOSE queued by now.
                        let _closed = self.audio.effect_completion.prepare();
                        self.audio.effect_completion.start(repeats);
                        self.audio
                            .effect_completion
                            .enqueue_opened()
                            .map_err(completion_error)?;
                        self.audio.effect_device_open = true;
                        self.audio.effect_completion.write_result(true);
                        self.audio.effect_played_frames = 0;
                    }
                    self.audio.effect_voice = info.map(|info| Voice {
                        source: selected,
                        info,
                        started_ms: self.audio.milliseconds,
                        repeats,
                        origin: location,
                        command: opcode,
                    });
                }
            }
            b"SL" => {
                source = self.audio.music_voice.map(|v| v.source);
                self.audio.music_repeats = if values[0] == 0 {
                    -1
                } else {
                    i32::from(values[0])
                };
            }
            b"SF" => {
                source = self.audio.music_voice.map(|v| v.source);
                if values[0] <= 1 {
                    self.audio.music_voice = None;
                    self.audio.music = 0;
                    self.audio.music_repeats = -1;
                    action = Action::Stop;
                }
            }
            b"SR" => {
                source = self.audio.music_voice.map(|v| v.source);
                if let Some(live) = live {
                    if let Some(music) = live.music {
                        self.audio.music_repeats = music.remaining_repeats.map_or(-1, i32::from);
                    } else if self.audio.music_voice.is_some() {
                        self.audio.music = 0;
                        self.audio.music_repeats = -1;
                    }
                }
                self.memory.write_words(
                    reference(operands, 1)?,
                    &[self.audio.music, self.audio.music_repeats as u16, 0, 0],
                )?;
                action = Action::Query;
            }
            b"SC" => {
                source = self.audio.music_voice.map(|v| v.source);
                let words = if let Some(live) = live {
                    live.music.map_or([999; 4], |music| {
                        let frames = music.position_75hz;
                        [
                            music.physical_track.wrapping_sub(1),
                            (frames / (60 * 75)) as u16,
                            (frames / 75 % 60) as u16,
                            (frames % 75) as u16,
                        ]
                    })
                } else if let Some(voice) = self.audio.music_voice {
                    let frames = (self.audio.milliseconds - voice.started_ms) * 75 / 1000;
                    [
                        match voice.source {
                            Source::Cd(track) => track.wrapping_sub(1),
                            _ => return Err(ErrorKind::Operand),
                        },
                        (frames / (60 * 75)) as u16,
                        (frames / 75 % 60) as u16,
                        (frames % 75) as u16,
                    ]
                } else {
                    [999; 4]
                };
                self.memory.write_words(reference(operands, 0)?, &words)?;
                action = Action::Query;
            }
            b"SU" => {
                source = self.audio.effect_voice.map(|v| v.source);
                let elapsed = if let Some(live) = live {
                    live.effect_elapsed_ms
                } else {
                    self.audio.effect_elapsed()
                };
                self.memory
                    .write(reference(operands, 0)?, u16::from(elapsed.is_some()))?;
                let elapsed = elapsed.unwrap_or(0);
                self.memory.write(reference(operands, 1)?, elapsed as u16)?;
                action = Action::Query;
            }
            b"SO" => {
                source = None;
                let capabilities = host.audio_capabilities();
                self.memory.write_words(
                    reference(operands, 0)?,
                    &[capabilities.channels, capabilities.volume, 0, 0, 0, 0],
                )?;
                action = Action::Query;
            }
            b"SW" => {
                source = None;
                let valid = matches!(values[1], 1 | 2)
                    && matches!(values[2], 11 | 22 | 44)
                    && matches!(values[3], 8 | 16);
                self.memory
                    .write(reference(operands, 0)?, if valid { 2 } else { 0 })?;
                action = Action::Query;
            }
            b"SI" => {
                source = None;
                if values[0] <= 2 {
                    self.memory.write(0, u16::from(values[0] == 2))?;
                }
                action = Action::Query;
            }
            b"SA" => {
                source = None;
                match values[0] {
                    0 => self.audio.cache_kib = values[1],
                    1 => self.audio.stereo_kib = values[1],
                    2 => self.audio.cache_slots = values[1],
                    _ => {}
                }
            }
            b"ST" => {
                source = self.audio.effect_voice.map(|voice| voice.source);
                fade_ms = u32::from(values[0]) * 100;
                action = Action::Fade;
                if live.map_or(self.audio.effect_voice.is_some(), |status| {
                    status.effect_elapsed_ms.is_some()
                }) {
                    self.audio
                        .trace(host, location, opcode, action, source, (fade_ms, true));
                    host.audio_wait(fade_ms)?;
                    self.audio.waited(host)?;
                    if self.audio.live_clock {
                        self.audio.effect_voice = None;
                    } else {
                        self.audio.stop_effect()?;
                    }
                    action = Action::Stop;
                }
            }
            b"SV" => {
                source = self.audio.effect_voice.map(|voice| voice.source);
                let flags = values[0];
                if flags & 4 == 0 {
                    if !self.audio.volume_set && flags & 3 != 3 {
                        return Err(ErrorKind::Unimplemented(opcode));
                    }
                    let volume = (values[1] & 255) * 257;
                    if flags & 1 != 0 {
                        self.audio.volume[0] = volume;
                    }
                    if flags & 2 != 0 {
                        self.audio.volume[1] = volume;
                    }
                    self.audio.volume_set = true;
                    action = Action::Volume;
                } else {
                    let [left, right] = self.audio.volume.map(|v| v & 255);
                    let value = match flags & 3 {
                        1 => left,
                        2 => right,
                        3 => right + left / 2,
                        _ => 0,
                    };
                    self.memory.write(reference(operands, 1)?, value)?;
                    action = Action::Query;
                }
            }
            b"MV" => {
                source = None;
                self.audio.movie_volume = values[0];
                action = Action::Stored;
            }
            _ => return Err(ErrorKind::Unimplemented(opcode)),
        }
        self.audio
            .trace(host, location, opcode, action, source, (fade_ms, available));
        Ok(false)
    }
}

fn completion_error(error: crate::audio::Error) -> ErrorKind {
    match error {
        crate::audio::Error::Allocation(_) => ErrorKind::Allocation("effect completion queue"),
        _ => ErrorKind::Bounds("effect completion queue"),
    }
}
