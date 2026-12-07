//! Software audio processing with an injected output sink.

use std::io;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use system35_core::audio::completion::{DoneAction, EffectCompletionState};
use system35_core::audio::{Metadata, Pcm};
use system35_core::vm::audio::{Action, Source, Trace, fade_volume};

pub const OUTPUT_RATE: u32 = 44100;

/// Only the desktop backend opens a device. Tests supply a capture sink.
pub trait OutputSink: Send {
    fn write(&mut self, frames: &[[i16; 2]]) -> io::Result<()>;
    fn queued_frames(&mut self) -> io::Result<u64>;
    fn reset(&mut self) -> io::Result<()>;
    /// A complete source buffer before resampling, gain or mixing. For effects,
    /// this records every modeled write attempt, including a rejected busy
    /// write. `effect_write_result` reports whether the attempt was accepted.
    fn source(&mut self, _: &Trace, _: &Pcm) -> io::Result<()> {
        Ok(())
    }
    fn event(&mut self, _: &Trace) -> io::Result<()> {
        Ok(())
    }
    /// Result of a modeled effect-header write, separate from mixed output
    /// backpressure. No native driver error code is implied by rejection.
    fn effect_write_result(&mut self, _: &Trace, _: bool) -> io::Result<()> {
        Ok(())
    }
}

const CHUNK_FRAMES: usize = OUTPUT_RATE as usize / 100;
const TARGET_QUEUED_FRAMES: u64 = OUTPUT_RATE as u64 / 20;
const MAX_QUEUED_FRAMES: u64 = OUTPUT_RATE as u64 / 2;
const CACHE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceSnapshot {
    pub source: Source,
    pub sample_rate: u32,
    /// Frame position within the current repeat.
    pub position_frames: u64,
    /// Total frames consumed since this source started, across repeats.
    pub elapsed_frames: u64,
    /// None is infinite; a positive value includes the current play.
    pub remaining_repeats: Option<u16>,
}

impl VoiceSnapshot {
    pub fn position_ms(self) -> u64 {
        self.position_frames.saturating_mul(1000) / u64::from(self.sample_rate.max(1))
    }
    pub fn elapsed_ms(self) -> u64 {
        self.elapsed_frames.saturating_mul(1000) / u64::from(self.sample_rate.max(1))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub music: Option<VoiceSnapshot>,
    pub effect: Option<VoiceSnapshot>,
}

#[derive(Clone)]
struct Voice {
    pcm: Arc<Pcm>,
    trace: Trace,
    started: u64,
    /// Total cycles allowed since started, including any already consumed.
    cycles: Option<u64>,
    notified_cycles: u64,
}

impl Voice {
    fn elapsed(&self, frame: u64) -> u64 {
        let frames = u128::from(frame.saturating_sub(self.started))
            * u128::from(self.pcm.sample_rate)
            / u128::from(OUTPUT_RATE);
        frames.min(u128::from(u64::MAX)) as u64
    }
    fn snapshot(&self, frame: u64) -> Option<VoiceSnapshot> {
        let elapsed = self.elapsed(frame);
        let frames = self.pcm.frame_count();
        let cycle = elapsed / frames;
        if self.cycles.is_some_and(|limit| cycle >= limit) {
            return None;
        }
        Some(VoiceSnapshot {
            source: self.trace.source?,
            sample_rate: self.pcm.sample_rate,
            position_frames: elapsed % frames,
            elapsed_frames: elapsed,
            remaining_repeats: self
                .cycles
                .map(|limit| limit.saturating_sub(cycle).min(u64::from(u16::MAX)) as u16),
        })
    }
    fn sample(&self, frame: u64) -> [i32; 2] {
        let Some(snapshot) = self.snapshot(frame) else {
            return [0; 2];
        };
        let align = usize::from(self.pcm.block_align());
        let bytes = &self.pcm.data[snapshot.position_frames as usize * align..];
        let sample = |channel: usize| {
            let at = channel * usize::from(self.pcm.bits_per_sample / 8);
            match self.pcm.bits_per_sample {
                8 => (i32::from(bytes[at]) - 128) << 8,
                16 => i32::from(i16::from_le_bytes([bytes[at], bytes[at + 1]])),
                24 => i32::from_le_bytes([0, bytes[at], bytes[at + 1], bytes[at + 2]]) >> 16,
                32 => {
                    i32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
                        >> 16
                }
                _ => 0,
            }
        };
        [sample(0), sample(usize::from(self.pcm.channels > 1))]
    }
}

#[derive(Clone, Copy)]
struct Fade {
    started: u64,
    duration_ms: u32,
    volume: [u16; 2],
}

/// Two independent voices, evaluated only from an output frame number.
/// Source rates use nearest-frame resampling; CDDA needs no conversion.
/// Effects receive software gain; music stays at its source level.
pub struct Mixer {
    position: u64,
    music: Option<Voice>,
    effect: Option<Voice>,
    volume: [u16; 2],
    fade: Option<Fade>,
}

impl Default for Mixer {
    fn default() -> Self {
        Self::new()
    }
}

impl Mixer {
    pub fn new() -> Self {
        Self {
            position: 0,
            music: None,
            effect: None,
            volume: [u16::MAX; 2],
            fade: None,
        }
    }
    pub fn position(&self) -> u64 {
        self.position
    }
    /// Rewind only unconsumed output after resetting a sink queue.
    pub fn set_position(&mut self, frame: u64) {
        self.position = frame;
    }
    pub fn has_voices(&self) -> bool {
        self.music.is_some() || self.effect.is_some()
    }

    pub fn apply(&mut self, event: Trace, pcm: Option<Arc<Pcm>>) -> io::Result<()> {
        let music = matches!(event.source, Some(Source::Cd(_)))
            || matches!(event.command.bytes(), b"SS" | b"SF" | b"SL");
        match event.action {
            Action::Play => {
                let voice = if let Some(pcm) = pcm {
                    validate_pcm(&pcm)?;
                    Some(Voice {
                        pcm,
                        trace: event,
                        started: self.position,
                        cycles: (event.repeats != 0).then_some(u64::from(event.repeats)),
                        notified_cycles: 0,
                    })
                } else {
                    None
                };
                if music {
                    self.music = voice;
                } else {
                    self.effect = voice;
                    self.volume = event.volume;
                    self.fade = None;
                }
            }
            Action::Stop => {
                if music {
                    self.music = None;
                } else {
                    self.effect = None;
                    self.fade = None;
                }
            }
            Action::Configure if event.command.bytes() == b"SL" => {
                if let Some(voice) = &mut self.music {
                    let cycle = voice.elapsed(self.position) / voice.pcm.frame_count();
                    voice.cycles = (event.repeats != 0)
                        .then_some(cycle.saturating_add(u64::from(event.repeats)));
                }
            }
            Action::Volume => {
                self.volume = event.volume;
            }
            Action::Fade => {
                self.fade = self.effect.as_ref().map(|_| Fade {
                    started: self.position,
                    duration_ms: event.fade_ms,
                    volume: event.volume,
                });
            }
            _ => {}
        }
        Ok(())
    }

    pub fn snapshot(&self, frame: u64) -> Snapshot {
        Snapshot {
            music: self.music.as_ref().and_then(|voice| voice.snapshot(frame)),
            effect: if self.fade_finished(frame) {
                None
            } else {
                self.effect.as_ref().and_then(|voice| voice.snapshot(frame))
            },
        }
    }

    pub fn render(&mut self, output: &mut [[i16; 2]]) {
        for destination in output {
            let music = self
                .music
                .as_ref()
                .map_or([0; 2], |voice| voice.sample(self.position));
            let effect = if self.fade_finished(self.position) {
                [0; 2]
            } else {
                self.effect
                    .as_ref()
                    .map_or([0; 2], |voice| voice.sample(self.position))
            };
            let volume = self.fade.map_or(self.volume, |fade| {
                let elapsed = self
                    .position
                    .saturating_sub(fade.started)
                    .saturating_mul(1000)
                    / u64::from(OUTPUT_RATE);
                fade_volume(
                    fade.volume,
                    fade.duration_ms,
                    elapsed.min(u64::from(u32::MAX)) as u32,
                )
            });
            for channel in 0..2 {
                let effect =
                    i64::from(effect[channel]) * i64::from(volume[channel]) / i64::from(u16::MAX);
                destination[channel] = (i64::from(music[channel]) + effect)
                    .clamp(i64::from(i16::MIN), i64::from(i16::MAX))
                    as i16;
            }
            self.position = self.position.saturating_add(1);
        }
    }

    fn fade_finished(&self, frame: u64) -> bool {
        self.fade.is_some_and(|fade| {
            u128::from(frame.saturating_sub(fade.started)) * 1000
                >= u128::from(fade.duration_ms) * u128::from(OUTPUT_RATE)
        })
    }

    fn notifications(&mut self, frame: u64) -> io::Result<Vec<(Trace, Arc<Pcm>)>> {
        let mut events = Vec::new();
        // Music keeps its existing continuous schedule. Effect completion is
        // handled separately, after an explicit window-message dispatch.
        let slot = &mut self.music;
        let Some(voice) = slot else {
            return Ok(events);
        };
        let cycle = voice.elapsed(frame) / voice.pcm.frame_count();
        let complete = voice.cycles.is_some_and(|limit| cycle >= limit);
        let through = voice.cycles.map_or(cycle, |limit| cycle.min(limit));
        if through.saturating_sub(voice.notified_cycles) > 1024 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "more than 1024 audio repeats in one output interval",
            ));
        }
        for next in voice.notified_cycles + 1..=through {
            let ended = voice.cycles == Some(next);
            let mut event = voice.trace;
            event.action = if ended { Action::End } else { Action::Repeat };
            event.milliseconds = event.milliseconds.saturating_add(
                (u128::from(voice.pcm.frame_count()) * u128::from(next) * 1000
                    / u128::from(voice.pcm.sample_rate))
                .min(u128::from(u64::MAX)) as u64,
            );
            event.repeats = voice.cycles.map_or(0, |limit| {
                limit.saturating_sub(next).min(u64::from(u16::MAX)) as u16
            });
            events.push((event, voice.pcm.clone()));
        }
        voice.notified_cycles = through;
        if complete {
            *slot = None;
        }
        Ok(events)
    }
}

struct EffectBuffer {
    pcm: Arc<Pcm>,
    trace: Trace,
    started: u64,
    elapsed_before: u64,
    stopped_at: u64,
}

#[derive(Default)]
struct EffectPlayback {
    completion: EffectCompletionState,
    buffer: Option<EffectBuffer>,
    device_open: bool,
}

impl EffectPlayback {
    fn current_frames(buffer: &EffectBuffer, frame: u64) -> u64 {
        ((u128::from(frame.saturating_sub(buffer.started)) * u128::from(buffer.pcm.sample_rate)
            / u128::from(OUTPUT_RATE))
        .min(u128::from(buffer.pcm.frame_count()))) as u64
    }

    fn observe(&mut self, frame: u64) -> io::Result<()> {
        if !self.completion.header_in_queue() {
            return Ok(());
        }
        if let Some(buffer) = &mut self.buffer
            && Self::current_frames(buffer, frame) == buffer.pcm.frame_count()
        {
            self.completion.returned().map_err(completion_error)?;
            buffer.elapsed_before = buffer
                .elapsed_before
                .saturating_add(buffer.pcm.frame_count());
            buffer.stopped_at = buffer.pcm.frame_count();
        }
        Ok(())
    }

    /// This is the original effect reset, not every mixed-sink queue reset.
    fn reset(&mut self, mixer: &mut Mixer, frame: u64) -> io::Result<()> {
        self.observe(frame)?;
        self.completion.reset().map_err(completion_error)?;
        if let Some(buffer) = &mut self.buffer {
            // waveOutReset resets the handle's position, even while its old
            // active flag survives a failed replacement load.
            buffer.elapsed_before = 0;
            buffer.stopped_at = 0;
        }
        mixer.effect = None;
        mixer.fade = None;
        Ok(())
    }

    fn close_device(&mut self, mixer: &mut Mixer, frame: u64) -> io::Result<()> {
        self.reset(mixer, frame)?;
        // Closing before loading leaves the original active flag unchanged.
        // A later prepare on this already-closed device cannot post CLOSE twice.
        if self.device_open {
            self.completion.enqueue_closed().map_err(completion_error)?;
            self.device_open = false;
        }
        Ok(())
    }

    fn start(&mut self, mixer: &mut Mixer, trace: Trace, pcm: Arc<Pcm>) -> io::Result<()> {
        // Native SP reaches its CLOSE-only wait only after a successful load.
        // OPEN and old DONE entries stay in their ordinary FIFO order.
        self.completion.prepare();
        self.completion.start(trace.repeats);
        self.completion.enqueue_opened().map_err(completion_error)?;
        self.device_open = true;
        self.completion.write_result(true);
        self.buffer = Some(EffectBuffer {
            pcm: pcm.clone(),
            trace,
            started: mixer.position,
            elapsed_before: 0,
            stopped_at: 0,
        });
        let mut physical = trace;
        physical.repeats = 1;
        mixer.apply(physical, Some(pcm))
    }

    fn snapshot(&self, frame: u64) -> Option<VoiceSnapshot> {
        if !self.completion.logical_active() {
            return None;
        }
        let buffer = self.buffer.as_ref()?;
        let position = if self.completion.header_in_queue() {
            Self::current_frames(buffer, frame)
        } else {
            buffer.stopped_at
        };
        Some(VoiceSnapshot {
            source: buffer.trace.source?,
            sample_rate: buffer.pcm.sample_rate,
            position_frames: position,
            elapsed_frames: buffer.elapsed_before.saturating_add(
                if self.completion.header_in_queue() {
                    position
                } else {
                    0
                },
            ),
            remaining_repeats: if self.completion.infinite() {
                None
            } else {
                Some(self.completion.remaining().min(u32::from(u16::MAX)) as u16)
            },
        })
    }

    fn pump(
        &mut self,
        sink: &mut dyn OutputSink,
        mixer: &mut Mixer,
        frame: u64,
        milliseconds: u64,
    ) -> io::Result<()> {
        self.observe(frame)?;
        let action = self.completion.dispatch_one();
        if action == DoneAction::Ignore {
            return Ok(());
        }
        let Some(buffer) = &mut self.buffer else {
            return Ok(());
        };
        let mut event = buffer.trace;
        event.action = if action == DoneAction::TryWrite {
            Action::Repeat
        } else {
            Action::End
        };
        event.milliseconds = milliseconds;
        event.volume = mixer.volume;
        event.repeats = if self.completion.infinite() {
            0
        } else {
            self.completion.remaining().min(u32::from(u16::MAX)) as u16
        };
        sink.event(&event)?;
        if action == DoneAction::TryWrite {
            // Software device policy: do not submit a reused header twice
            // while it is in queue. A failed original write is not retried.
            let accepted = self.device_open && !self.completion.header_in_queue();
            sink.source(&event, &buffer.pcm)?;
            sink.effect_write_result(&event, accepted)?;
            self.completion.write_result(accepted);
            if accepted {
                reset_mix(sink, mixer)?;
                buffer.started = mixer.position;
                buffer.stopped_at = 0;
                let mut physical = event;
                physical.action = Action::Play;
                physical.repeats = 1;
                // A header rewrite retains the current device gain and the
                // same fade deadline. It is not a new SP command.
                let fade = mixer.fade;
                mixer.apply(physical, Some(buffer.pcm.clone()))?;
                mixer.fade = fade;
            }
        } else {
            reset_mix(sink, mixer)?;
            self.close_device(mixer, mixer.position)?;
            self.completion.close();
            self.buffer = None;
        }
        Ok(())
    }
}

fn completion_error(error: system35_core::audio::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}

fn reset_mix(sink: &mut dyn OutputSink, mixer: &mut Mixer) -> io::Result<()> {
    let queued = sink.queued_frames()?;
    mixer.set_position(mixer.position.saturating_sub(queued));
    sink.reset()
}

fn playback_snapshot(mixer: &Mixer, effect: &EffectPlayback, frame: u64) -> Snapshot {
    Snapshot {
        music: mixer.snapshot(frame).music,
        effect: effect.snapshot(frame),
    }
}

fn publish(
    shared: &Mutex<Shared>,
    mixer: &Mixer,
    effect: &mut EffectPlayback,
    frame: u64,
) -> io::Result<()> {
    effect.observe(frame)?;
    let mut shared = shared
        .lock()
        .map_err(|_| io::Error::other("audio state lock poisoned"))?;
    shared.snapshot = playback_snapshot(mixer, effect, frame);
    shared.pending_messages = effect.completion.pending_messages();
    Ok(())
}

fn has_physical_voices(mixer: &Mixer, effect: &EffectPlayback) -> bool {
    mixer.music.is_some() || effect.completion.header_in_queue()
}

fn is_music(event: &Trace) -> bool {
    matches!(event.source, Some(Source::Cd(_)))
        || matches!(event.command.bytes(), b"SS" | b"SF" | b"SL")
}

/// The source formats this mixer plays. A loader checks a source's metadata
/// here before reporting it available; the decoded PCM is checked again.
pub fn check_playable(metadata: Metadata) -> io::Result<()> {
    if metadata.frame_count == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "source has no audio frames",
        ));
    }
    if metadata.sample_rate == 0
        || metadata.sample_rate > 192_000
        || !matches!(metadata.channels, 1 | 2)
        || !matches!(metadata.bits_per_sample, 8 | 16 | 24 | 32)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "unsupported source format: {} Hz, {} channels, {} bits",
                metadata.sample_rate, metadata.channels, metadata.bits_per_sample
            ),
        ));
    }
    Ok(())
}

fn validate_pcm(pcm: &Pcm) -> io::Result<()> {
    check_playable(pcm.metadata())?;
    if !pcm
        .data
        .len()
        .is_multiple_of(usize::from(pcm.block_align().max(1)))
        || pcm.data.len() as u64 > system35_core::audio::MAX_PCM_BYTES
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported or invalid PCM source",
        ));
    }
    Ok(())
}

type Loader = Box<dyn FnMut(Source) -> io::Result<Option<Pcm>> + Send>;
enum Message {
    Prepare(Trace, mpsc::SyncSender<io::Result<()>>),
    Event(Trace),
    Flush(mpsc::SyncSender<io::Result<()>>),
    Pump(u64, mpsc::SyncSender<io::Result<()>>),
}
#[derive(Default)]
struct Shared {
    snapshot: Snapshot,
    pending_messages: u32,
    error: Option<(io::ErrorKind, String)>,
}

/// A bounded command queue feeds one decoder/mixer thread. GUI waits and
/// rendering do not own its clock. Drop cancels output and joins the worker.
pub struct AudioRuntime {
    sender: mpsc::SyncSender<Message>,
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<io::Result<()>>>,
}

impl AudioRuntime {
    /// Stop the target before the caller reads a replacement's metadata.
    pub fn prepare(&mut self, event: Trace) -> io::Result<()> {
        self.check()?;
        let (sender, receiver) = mpsc::sync_channel(1);
        self.send(Message::Prepare(event, sender))?;
        match receiver.recv_timeout(Duration::from_secs(30)) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "audio replacement preparation timed out",
            )),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                self.finish()?;
                Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "audio worker stopped before replacement preparation",
                ))
            }
        }
    }
    pub fn start(sink: Box<dyn OutputSink>, loader: Loader) -> io::Result<Self> {
        let (sender, receiver) = mpsc::sync_channel(256);
        let shared = Arc::new(Mutex::new(Shared::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let status = shared.clone();
        let cancel = stop.clone();
        let worker = thread::Builder::new()
            .name("system35-audio".into())
            .spawn(move || {
                let result = worker(sink, loader, receiver, &status, &cancel);
                if let Err(error) = &result
                    && let Ok(mut shared) = status.lock()
                {
                    shared.error = Some((error.kind(), error.to_string()));
                    shared.snapshot = Snapshot::default();
                }
                result
            })?;
        Ok(Self {
            sender,
            shared,
            stop,
            worker: Some(worker),
        })
    }

    pub fn submit(&mut self, event: Trace) -> io::Result<()> {
        self.check()?;
        self.send(Message::Event(event))
    }

    /// Barrier for a status query immediately following a play/stop command.
    pub fn flush(&mut self) -> io::Result<()> {
        self.check()?;
        let (sender, receiver) = mpsc::sync_channel(1);
        self.send(Message::Flush(sender))?;
        match receiver.recv_timeout(Duration::from_secs(30)) {
            Ok(result) => result?,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "audio synchronization timed out",
                ));
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                // The receiver can close just before the worker publishes its
                // error. Joining closes that race and preserves the cause.
                self.finish()?;
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "audio worker stopped before synchronization",
                ));
            }
        }
        self.check()
    }
    pub fn synchronize(&mut self) -> io::Result<()> {
        self.flush()
    }

    /// Dispatch at most one posted effect OPEN, CLOSE or DONE. Empty queues do not
    /// send a worker message; querying or flushing does not call this method.
    pub fn pump(&mut self, milliseconds: u64) -> io::Result<()> {
        self.check()?;
        if self
            .shared
            .lock()
            .map_err(|_| io::Error::other("audio state lock poisoned"))?
            .pending_messages
            == 0
        {
            return Ok(());
        }
        let (sender, receiver) = mpsc::sync_channel(1);
        self.send(Message::Pump(milliseconds, sender))?;
        match receiver.recv_timeout(Duration::from_secs(30)) {
            Ok(result) => result?,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "audio notification pump timed out",
                ));
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                self.finish()?;
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "audio worker stopped before notification dispatch",
                ));
            }
        }
        self.check()
    }

    /// Positions subtract the sink's queued frames and therefore describe
    /// consumed output, rather than the mixer's approximately 50 ms lead.
    pub fn snapshot(&self) -> io::Result<Snapshot> {
        self.check()?;
        Ok(self
            .shared
            .lock()
            .map_err(|_| io::Error::other("audio state lock poisoned"))?
            .snapshot)
    }

    pub fn finish(&mut self) -> io::Result<()> {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker
                .join()
                .map_err(|_| io::Error::other("audio worker panicked"))??;
        }
        self.check_error()
    }
    pub fn join(&mut self) -> io::Result<()> {
        self.finish()
    }

    fn send(&self, message: Message) -> io::Result<()> {
        self.sender.try_send(message).map_err(|error| match error {
            mpsc::TrySendError::Full(_) => {
                io::Error::new(io::ErrorKind::WouldBlock, "audio command queue is full")
            }
            mpsc::TrySendError::Disconnected(_) => self.check_error().err().unwrap_or_else(|| {
                io::Error::new(io::ErrorKind::BrokenPipe, "audio worker stopped")
            }),
        })
    }
    fn check_error(&self) -> io::Result<()> {
        if let Some((kind, message)) = &self
            .shared
            .lock()
            .map_err(|_| io::Error::other("audio state lock poisoned"))?
            .error
        {
            return Err(io::Error::new(*kind, message.clone()));
        }
        Ok(())
    }
    fn check(&self) -> io::Result<()> {
        self.check_error()?;
        if self.stop.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "audio worker stopped",
            ));
        }
        Ok(())
    }
}
impl Drop for AudioRuntime {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

fn worker(
    mut sink: Box<dyn OutputSink>,
    mut loader: Loader,
    receiver: mpsc::Receiver<Message>,
    shared: &Mutex<Shared>,
    stop: &AtomicBool,
) -> io::Result<()> {
    let result = work(&mut *sink, &mut loader, receiver, shared, stop);
    let reset = sink.reset();
    if let Ok(mut shared) = shared.lock() {
        shared.snapshot = Snapshot::default();
        shared.pending_messages = 0;
    }
    result.and(reset)
}

fn work(
    sink: &mut dyn OutputSink,
    loader: &mut Loader,
    receiver: mpsc::Receiver<Message>,
    shared: &Mutex<Shared>,
    stop: &AtomicBool,
) -> io::Result<()> {
    let mut mixer = Mixer::new();
    let mut effect = EffectPlayback::default();
    let mut cache: Vec<(Source, Arc<Pcm>)> = Vec::new();
    let mut cached_bytes = 0;
    let mut output = [[0; 2]; CHUNK_FRAMES];
    let origin = Instant::now();
    while !stop.load(Ordering::Acquire) {
        let mut queued = sink.queued_frames()?;
        if queued > MAX_QUEUED_FRAMES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "audio sink queue exceeds half a second",
            ));
        }
        let mut playhead = mixer.position.saturating_sub(queued);
        effect.observe(playhead)?;
        for (event, pcm) in mixer.notifications(playhead)? {
            sink.event(&event)?;
            if event.action == Action::Repeat && !matches!(event.source, Some(Source::Cd(_))) {
                sink.source(&event, &pcm)?;
            }
        }
        publish(shared, &mixer, &mut effect, playhead)?;
        let message = match receiver.recv_timeout(Duration::from_millis(
            if queued < TARGET_QUEUED_FRAMES && has_physical_voices(&mixer, &effect) {
                0
            } else {
                2
            },
        )) {
            Ok(message) => Some(message),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        if let Some(message) = message {
            match message {
                Message::Prepare(event, answer) => {
                    queued = sink.queued_frames()?;
                    playhead = mixer.position.saturating_sub(queued);
                    mixer.set_position(playhead);
                    sink.reset()?;
                    queued = 0;
                    if is_music(&event) {
                        mixer.apply(event, None)?;
                    } else {
                        effect.close_device(&mut mixer, playhead)?;
                    }
                    publish(shared, &mixer, &mut effect, mixer.position)?;
                    let _ = answer.send(Ok(()));
                }
                Message::Flush(answer) => {
                    let queued = sink.queued_frames()?;
                    playhead = mixer.position.saturating_sub(queued);
                    publish(shared, &mixer, &mut effect, playhead)?;
                    let _ = answer.send(Ok(()));
                }
                Message::Pump(milliseconds, answer) => {
                    queued = sink.queued_frames()?;
                    playhead = mixer.position.saturating_sub(queued);
                    effect.pump(sink, &mut mixer, playhead, milliseconds)?;
                    queued = sink.queued_frames()?;
                    playhead = mixer.position.saturating_sub(queued);
                    publish(shared, &mixer, &mut effect, playhead)?;
                    let _ = answer.send(Ok(()));
                }
                Message::Event(event) => {
                    // Runtime notifications follow consumed frames. VM polling
                    // may report the same boundary later; do not dispatch twice.
                    if !matches!(event.action, Action::End | Action::Repeat) {
                        sink.event(&event)?;
                    }
                    // Native SP/SQ close the previous effect before loading.
                    // Rewind only queued frames, preserving the other voice.
                    if matches!(
                        event.action,
                        Action::Play | Action::Stop | Action::Volume | Action::Fade
                    ) || (event.action == Action::Configure && event.command.bytes() == b"SL")
                    {
                        queued = sink.queued_frames()?;
                        playhead = mixer.position.saturating_sub(queued);
                        sink.reset()?;
                        queued = 0;
                        mixer.set_position(playhead);
                        effect.observe(playhead)?;
                        if event.action == Action::Play {
                            if is_music(&event) {
                                mixer.apply(event, None)?;
                            } else {
                                effect.close_device(&mut mixer, playhead)?;
                            }
                        } else if event.action == Action::Stop && !is_music(&event) {
                            effect.close_device(&mut mixer, playhead)?;
                            effect.completion.close();
                            effect.buffer = None;
                        }
                    }
                    let pcm = if matches!(event.action, Action::Play | Action::Preload)
                        && event.available
                    {
                        if let Some(source) = event.source {
                            if let Some((_, pcm)) = cache.iter().find(|(key, _)| *key == source) {
                                Some(pcm.clone())
                            } else if let Some(pcm) = load_while_playing(
                                loader,
                                source,
                                sink,
                                &mut mixer,
                                &mut effect,
                                shared,
                                stop,
                            )? {
                                validate_pcm(&pcm)?;
                                let pcm = Arc::new(pcm);
                                if !matches!(source, Source::Cd(_)) && pcm.data.len() <= CACHE_BYTES
                                {
                                    while cached_bytes + pcm.data.len() > CACHE_BYTES
                                        || cache.len() >= 256
                                    {
                                        let (_, old) = cache.remove(0);
                                        cached_bytes -= old.data.len();
                                    }
                                    cached_bytes += pcm.data.len();
                                    cache.push((source, pcm.clone()));
                                }
                                Some(pcm)
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    if event.action == Action::Play {
                        queued = sink.queued_frames()?;
                        playhead = mixer.position.saturating_sub(queued);
                        if queued != 0 {
                            sink.reset()?;
                        }
                        queued = 0;
                        mixer.set_position(playhead);
                        if !mixer.has_voices() {
                            let elapsed = origin.elapsed().as_nanos() * u128::from(OUTPUT_RATE)
                                / 1_000_000_000;
                            mixer.set_position(
                                mixer.position.max(elapsed.min(u128::from(u64::MAX)) as u64),
                            );
                        }
                        if let Some(pcm) = &pcm {
                            sink.source(&event, pcm)?;
                            if !is_music(&event) {
                                sink.effect_write_result(&event, true)?;
                            }
                        }
                    }
                    if event.action == Action::Play && !is_music(&event) {
                        if let Some(pcm) = pcm {
                            effect.start(&mut mixer, event, pcm)?;
                        }
                    } else {
                        mixer.apply(event, pcm)?;
                    }
                    publish(
                        shared,
                        &mixer,
                        &mut effect,
                        mixer.position.saturating_sub(queued),
                    )?;
                }
            }
        }
        feed(sink, &mut mixer, &effect, queued, &mut output)?;
    }
    Ok(())
}

fn feed(
    sink: &mut dyn OutputSink,
    mixer: &mut Mixer,
    effect: &EffectPlayback,
    queued: u64,
    output: &mut [[i16; 2]; CHUNK_FRAMES],
) -> io::Result<()> {
    if has_physical_voices(mixer, effect) && queued < TARGET_QUEUED_FRAMES {
        let count = (TARGET_QUEUED_FRAMES - queued).min(CHUNK_FRAMES as u64) as usize;
        let before = mixer.position;
        mixer.render(&mut output[..count]);
        match sink.write(&output[..count]) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                mixer.set_position(before);
                thread::sleep(Duration::from_millis(2));
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Keep the unaffected voice supplied while synchronous source I/O completes.
/// Requests stay ordered; a status barrier waits for the replacement to load.
fn load_while_playing(
    loader: &mut Loader,
    source: Source,
    sink: &mut dyn OutputSink,
    mixer: &mut Mixer,
    effect: &mut EffectPlayback,
    shared: &Mutex<Shared>,
    stop: &AtomicBool,
) -> io::Result<Option<Pcm>> {
    thread::scope(|scope| {
        let loading = thread::Builder::new()
            .name("system35-audio-load".into())
            .spawn_scoped(scope, move || loader(source))?;
        let mut output = [[0; 2]; CHUNK_FRAMES];
        while !loading.is_finished() {
            if !stop.load(Ordering::Acquire) {
                let queued = sink.queued_frames()?;
                if queued > MAX_QUEUED_FRAMES {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "audio sink queue exceeds half a second",
                    ));
                }
                let playhead = mixer.position.saturating_sub(queued);
                effect.observe(playhead)?;
                for (event, pcm) in mixer.notifications(playhead)? {
                    sink.event(&event)?;
                    if event.action == Action::Repeat
                        && !matches!(event.source, Some(Source::Cd(_)))
                    {
                        sink.source(&event, &pcm)?;
                    }
                }
                publish(shared, mixer, effect, playhead)?;
                feed(sink, mixer, effect, queued, &mut output)?;
            }
            thread::sleep(Duration::from_millis(1));
        }
        loading
            .join()
            .map_err(|_| io::Error::other("audio source loader panicked"))?
    })
}
