use std::io;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};
use std::thread;
use std::time::{Duration, Instant};
use system35_core::audio::Pcm;
use system35_core::sco::{ExecutablePage, InstructionKind, Opcode};
use system35_core::vm::{
    Location,
    audio::{Action, Source, Trace, fade_volume},
};
use system35_host::audio_runtime::{AudioRuntime, Mixer, OUTPUT_RATE, OutputSink};

fn opcode(command: &[u8]) -> Opcode {
    let mut body = command.to_vec();
    for _ in 0..16 {
        body.extend([0x40, 0x7f]);
    }
    let mut bytes = b"S350".to_vec();
    bytes.extend(32_u32.to_le_bytes());
    bytes.extend((32 + body.len() as u32).to_le_bytes());
    bytes.resize(32, 0);
    bytes.extend(body);
    let page = ExecutablePage::decode(&bytes).unwrap();
    let instruction = page.instruction(32, false, |_| Some(0)).unwrap();
    let InstructionKind::Command { opcode, .. } = instruction.kind else {
        panic!("expected command");
    };
    opcode
}

fn event(source: Source, repeats: u16) -> Trace {
    Trace {
        location: Location {
            page: 1,
            offset: 32,
        },
        command: opcode(if matches!(source, Source::Cd(_)) {
            b"SS"
        } else {
            b"SP"
        }),
        action: Action::Play,
        source: Some(source),
        milliseconds: 0,
        repeats,
        volume: [u16::MAX; 2],
        fade_ms: 0,
        available: true,
        movie_volume: 0,
    }
}

fn pcm(samples: &[i16]) -> Pcm {
    Pcm {
        sample_rate: OUTPUT_RATE,
        channels: 1,
        bits_per_sample: 16,
        data: samples
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect(),
    }
}

#[test]
fn unsigned_mono_resamples_by_frames_and_finishes_at_the_exact_boundary() {
    let mut mixer = Mixer::new();
    let source = Pcm {
        sample_rate: 22_050,
        channels: 1,
        bits_per_sample: 8,
        data: vec![128, 255, 0],
    };
    mixer
        .apply(event(Source::Effect(1), 1), Some(Arc::new(source)))
        .unwrap();
    let mut frames = [[0; 2]; 7];
    mixer.render(&mut frames);
    assert_eq!(
        frames,
        [
            [0; 2],
            [0; 2],
            [32512; 2],
            [32512; 2],
            [-32768; 2],
            [-32768; 2],
            [0; 2]
        ]
    );
    assert!(mixer.snapshot(5).effect.is_some());
    assert!(mixer.snapshot(6).effect.is_none());
}

#[test]
fn finite_and_infinite_repeats_include_the_current_play() {
    for repeats in [0, 1, 2, 3] {
        let mut mixer = Mixer::new();
        mixer
            .apply(
                event(Source::Effect(1), repeats),
                Some(Arc::new(pcm(&[1000, -2000]))),
            )
            .unwrap();
        let mut frames = [[0; 2]; 8];
        mixer.render(&mut frames);
        for (index, frame) in frames.iter().enumerate() {
            let expected = if repeats == 0 || index < usize::from(repeats) * 2 {
                [1000, -2000][index % 2]
            } else {
                0
            };
            assert_eq!(*frame, [expected; 2]);
        }
    }
}

#[test]
fn replacing_the_effect_keeps_music_and_mixing_saturates() {
    let mut mixer = Mixer::new();
    mixer
        .apply(event(Source::Cd(2), 0), Some(Arc::new(pcm(&[1000]))))
        .unwrap();
    mixer
        .apply(event(Source::Effect(1), 0), Some(Arc::new(pcm(&[2000]))))
        .unwrap();
    let mut frames = [[0; 2]; 1];
    mixer.render(&mut frames);
    assert_eq!(frames[0], [3000; 2]);
    mixer
        .apply(event(Source::Effect(2), 0), Some(Arc::new(pcm(&[32767]))))
        .unwrap();
    mixer.render(&mut frames);
    assert_eq!(frames[0], [32767; 2]);
    let mut stop = event(Source::Effect(2), 0);
    stop.action = Action::Stop;
    mixer.apply(stop, None).unwrap();
    mixer.render(&mut frames);
    assert_eq!(frames[0], [1000; 2]);
    stop.command = opcode(b"SS");
    stop.source = None;
    mixer.apply(stop, None).unwrap();
    mixer.render(&mut frames);
    assert_eq!(frames[0], [0; 2]);
}

#[test]
fn sl_changes_remaining_music_cycles_without_restarting_its_position() {
    let mut mixer = Mixer::new();
    mixer
        .apply(event(Source::Cd(2), 0), Some(Arc::new(pcm(&[100, 200]))))
        .unwrap();
    mixer.render(&mut [[0; 2]; 3]);
    let mut configure = event(Source::Cd(2), 2);
    configure.command = opcode(b"SL");
    configure.action = Action::Configure;
    mixer.apply(configure, None).unwrap();
    let mut frames = [[0; 2]; 4];
    mixer.render(&mut frames);
    assert_eq!(frames, [[200; 2], [100; 2], [200; 2], [0; 2]]);
}

#[test]
fn effect_gain_and_fade_never_change_music_and_stop_at_the_deadline() {
    let mut mixer = Mixer::new();
    mixer
        .apply(event(Source::Cd(2), 0), Some(Arc::new(pcm(&[1000]))))
        .unwrap();
    mixer
        .apply(event(Source::Effect(1), 0), Some(Arc::new(pcm(&[10000]))))
        .unwrap();
    let mut fade = event(Source::Effect(1), 0);
    fade.command = opcode(b"ST");
    fade.action = Action::Fade;
    fade.volume = [65535, 32768];
    fade.fade_ms = 100;
    mixer.apply(fade, None).unwrap();
    let mut frame = [[0; 2]; 1];
    mixer.set_position(u64::from(OUTPUT_RATE) / 20);
    mixer.render(&mut frame);
    assert_eq!(frame[0], [3500, 5999]);
    mixer.set_position(u64::from(OUTPUT_RATE) / 10);
    mixer.render(&mut frame);
    assert_eq!(frame[0], [1000; 2]);
    assert!(mixer.snapshot(u64::from(OUTPUT_RATE) / 10).effect.is_none());
    assert!(mixer.snapshot(u64::from(OUTPUT_RATE) / 10).music.is_some());
}

#[test]
fn fade_uses_the_native_swapped_wrapping_dword_formula() {
    let mut mixer = Mixer::new();
    mixer
        .apply(event(Source::Effect(1), 0), Some(Arc::new(pcm(&[20000]))))
        .unwrap();
    let mut fade = event(Source::Effect(1), 0);
    fade.action = Action::Fade;
    fade.fade_ms = 200_000;
    fade.volume = [50000, 60000];
    mixer.apply(fade, None).unwrap();
    mixer.set_position(u64::from(OUTPUT_RATE) * 10);
    let mut frame = [[0; 2]; 1];
    mixer.render(&mut frame);
    let expected = fade_volume(fade.volume, fade.fade_ms, 10_000)
        .map(|gain| (20000_i64 * i64::from(gain) / 65535) as i16);
    assert_eq!(frame[0], expected);
    assert_ne!(
        expected[0],
        (20000_i64 * 60000 * 190_000 / 200_000 / 65535) as i16
    );
}

#[test]
fn stereo_samples_and_other_integer_depths_keep_their_sign() {
    for (bits, bytes) in [
        (16, vec![0xff, 0x7f, 0, 0x80]),
        (24, vec![0xff, 0xff, 0x7f, 0, 0, 0x80]),
        (32, vec![0xff, 0xff, 0xff, 0x7f, 0, 0, 0, 0x80]),
    ] {
        let mut mixer = Mixer::new();
        let source = Pcm {
            sample_rate: OUTPUT_RATE,
            channels: 2,
            bits_per_sample: bits,
            data: bytes,
        };
        mixer
            .apply(event(Source::Effect(1), 1), Some(Arc::new(source)))
            .unwrap();
        let mut frame = [[0; 2]; 1];
        mixer.render(&mut frame);
        assert_eq!(frame[0], [32767, -32768], "{bits}");
    }
}

#[test]
fn snapshots_distinguish_total_elapsed_from_the_current_repeat() {
    let mut mixer = Mixer::new();
    mixer
        .apply(event(Source::Effect(1), 0), Some(Arc::new(pcm(&[1; 441]))))
        .unwrap();
    mixer.render(&mut [[0; 2]; 1000]);
    let snapshot = mixer.snapshot(882).effect.unwrap();
    assert_eq!(snapshot.position_frames, 0);
    assert_eq!(snapshot.elapsed_frames, 882);
    assert_eq!((snapshot.position_ms(), snapshot.elapsed_ms()), (0, 20));
    assert_eq!(snapshot.remaining_repeats, None);
}

#[test]
fn invalid_pcm_is_rejected_before_sample_addressing() {
    let original = pcm(&[1]);
    for source in [
        Pcm {
            sample_rate: 0,
            ..original.clone()
        },
        Pcm {
            channels: 3,
            ..original.clone()
        },
        Pcm {
            bits_per_sample: 12,
            ..original.clone()
        },
        Pcm {
            data: vec![0],
            ..original.clone()
        },
        Pcm {
            data: Vec::new(),
            ..original
        },
    ] {
        assert!(
            Mixer::new()
                .apply(event(Source::Effect(1), 0), Some(Arc::new(source)))
                .is_err()
        );
    }
}

#[derive(Default)]
struct Captured {
    frames: Vec<[i16; 2]>,
    sources: Vec<(Trace, Pcm)>,
    events: Vec<Trace>,
    write_results: Vec<(Trace, bool)>,
    queued: u64,
    resets: u32,
    instant: bool,
    blocked_writes: u8,
    fail: bool,
}
struct Capture(Arc<Mutex<Captured>>);
impl OutputSink for Capture {
    fn write(&mut self, frames: &[[i16; 2]]) -> io::Result<()> {
        let mut state = self.0.lock().unwrap();
        if state.fail {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "synthetic sink failure",
            ));
        }
        if state.blocked_writes > 0 {
            state.blocked_writes -= 1;
            return Err(io::ErrorKind::WouldBlock.into());
        }
        state.frames.extend_from_slice(frames);
        if !state.instant {
            state.queued += frames.len() as u64;
        }
        Ok(())
    }
    fn queued_frames(&mut self) -> io::Result<u64> {
        Ok(self.0.lock().unwrap().queued)
    }
    fn reset(&mut self) -> io::Result<()> {
        let mut state = self.0.lock().unwrap();
        state.queued = 0;
        state.resets += 1;
        Ok(())
    }
    fn source(&mut self, event: &Trace, pcm: &Pcm) -> io::Result<()> {
        self.0.lock().unwrap().sources.push((*event, pcm.clone()));
        Ok(())
    }
    fn event(&mut self, event: &Trace) -> io::Result<()> {
        self.0.lock().unwrap().events.push(*event);
        Ok(())
    }
    fn effect_write_result(&mut self, event: &Trace, accepted: bool) -> io::Result<()> {
        self.0
            .lock()
            .unwrap()
            .write_results
            .push((*event, accepted));
        Ok(())
    }
}

#[test]
fn a_barrier_keeps_the_decode_error_when_the_worker_exits_before_answering() {
    let (entered, loading) = std::sync::mpsc::sync_channel(1);
    let (release, failed) = std::sync::mpsc::sync_channel(1);
    let mut runtime = AudioRuntime::start(
        Box::new(Capture(Arc::new(Mutex::new(Captured::default())))),
        Box::new(move |_| {
            entered.send(()).unwrap();
            failed.recv().unwrap();
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "synthetic decoder failure",
            ))
        }),
    )
    .unwrap();
    runtime.submit(event(Source::Effect(1), 1)).unwrap();
    loading.recv_timeout(Duration::from_secs(2)).unwrap();
    let unblock = thread::spawn(move || {
        thread::sleep(Duration::from_millis(20));
        release.send(()).unwrap();
    });
    let error = runtime.flush().unwrap_err();
    unblock.join().unwrap();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{error}");
    assert!(
        error.to_string().contains("synthetic decoder failure"),
        "{error}"
    );
}

#[test]
fn a_replacement_discards_the_previous_effect_queue_before_loading() {
    let state = Arc::new(Mutex::new(Captured::default()));
    let (entered, waiting) = std::sync::mpsc::sync_channel(1);
    let (pending_release, gate) = std::sync::mpsc::sync_channel(1);
    let mut runtime = AudioRuntime::start(
        Box::new(Capture(state.clone())),
        Box::new(move |source| {
            if source == Source::Effect(2) {
                entered.send(()).unwrap();
                gate.recv()
                    .map_err(|_| io::Error::other("loader gate closed"))?;
            }
            Ok(Some(pcm(&[1000; 10000])))
        }),
    )
    .unwrap();
    // Drop this sender before Runtime on an assertion failure.
    let release = pending_release;
    runtime.submit(event(Source::Effect(1), 0)).unwrap();
    runtime.flush().unwrap();
    wait_for(|| state.lock().unwrap().queued == 2205);
    let before = state.lock().unwrap().resets;
    runtime.submit(event(Source::Effect(2), 0)).unwrap();
    waiting.recv_timeout(Duration::from_secs(2)).unwrap();
    let observed = {
        let state = state.lock().unwrap();
        (state.queued, state.resets)
    };
    release.send(()).unwrap();
    runtime.flush().unwrap();
    runtime.finish().unwrap();
    assert_eq!(observed, (0, before + 1));
}

#[test]
fn music_continues_while_a_replacement_effect_is_loading() {
    let state = Arc::new(Mutex::new(Captured::default()));
    let (entered, waiting) = std::sync::mpsc::sync_channel(1);
    let (pending_release, gate) = std::sync::mpsc::sync_channel(1);
    let mut runtime = AudioRuntime::start(
        Box::new(Capture(state.clone())),
        Box::new(move |source| {
            if source == Source::Effect(2) {
                entered.send(()).unwrap();
                gate.recv()
                    .map_err(|_| io::Error::other("loader gate closed"))?;
            }
            Ok(Some(pcm(&[if matches!(source, Source::Cd(_)) {
                1000
            } else {
                2000
            }; 10000])))
        }),
    )
    .unwrap();
    let release = pending_release;
    runtime.submit(event(Source::Cd(2), 0)).unwrap();
    runtime.flush().unwrap();
    runtime.submit(event(Source::Effect(1), 0)).unwrap();
    runtime.flush().unwrap();
    wait_for(|| state.lock().unwrap().queued == 2205);
    let before = state.lock().unwrap().frames.len();
    runtime.submit(event(Source::Effect(2), 0)).unwrap();
    waiting.recv_timeout(Duration::from_secs(2)).unwrap();
    wait_for(|| state.lock().unwrap().frames.len() > before);
    let first = state.lock().unwrap().frames[before];
    release.send(()).unwrap();
    runtime.flush().unwrap();
    runtime.finish().unwrap();
    assert_eq!(first, [1000; 2]);
}

#[test]
fn preparation_cuts_a_voice_before_external_metadata_work_without_emitting_a_command() {
    let state = Arc::new(Mutex::new(Captured::default()));
    let mut runtime = AudioRuntime::start(
        Box::new(Capture(state.clone())),
        Box::new(|_| Ok(Some(pcm(&[1000; 10000])))),
    )
    .unwrap();
    runtime.submit(event(Source::Effect(1), 0)).unwrap();
    runtime.flush().unwrap();
    wait_for(|| state.lock().unwrap().queued == 2205);
    let before = state.lock().unwrap().events.len();
    runtime.prepare(event(Source::Effect(2), 1)).unwrap();
    // Closing before a replacement load does not clear the original active
    // flag. The closed handle's position policy is zero until the next play.
    assert_eq!(
        runtime.snapshot().unwrap().effect.unwrap().elapsed_frames,
        0
    );
    {
        let state = state.lock().unwrap();
        assert_eq!(state.queued, 0);
        assert_eq!(state.events.len(), before);
        assert_eq!(state.sources.len(), 1);
    }
    runtime.finish().unwrap();
}

fn wait_for(mut predicate: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while !predicate() {
        assert!(Instant::now() < deadline, "audio condition timed out");
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn worker_preloads_once_and_captures_every_effect_write_without_a_device() {
    let state = Arc::new(Mutex::new(Captured {
        instant: true,
        ..Captured::default()
    }));
    let loads = Arc::new(AtomicUsize::new(0));
    let count = loads.clone();
    let original = pcm(&[1234; 500]);
    let loaded = original.clone();
    let mut runtime = AudioRuntime::start(
        Box::new(Capture(state.clone())),
        Box::new(move |_| {
            count.fetch_add(1, Ordering::Relaxed);
            Ok(Some(loaded.clone()))
        }),
    )
    .unwrap();
    let mut preload = event(Source::Effect(1), 1);
    preload.action = Action::Preload;
    preload.command = opcode(b"SM");
    runtime.submit(preload).unwrap();
    runtime.submit(event(Source::Effect(1), 3)).unwrap();
    runtime.flush().unwrap();
    wait_for(|| {
        runtime.flush().unwrap();
        runtime.pump(123).unwrap();
        state
            .lock()
            .unwrap()
            .events
            .iter()
            .any(|event| event.action == Action::End)
    });
    runtime.finish().unwrap();
    let captured = state.lock().unwrap();
    assert_eq!(loads.load(Ordering::Relaxed), 1);
    assert_eq!(captured.sources.len(), 3);
    assert!(captured.sources.iter().all(|(_, pcm)| *pcm == original));
    assert_eq!(
        captured
            .events
            .iter()
            .filter(|event| event.action == Action::Repeat)
            .count(),
        2
    );
    assert!(captured.frames.contains(&[1234; 2]));
    assert!(captured.resets >= 2);
}

#[test]
fn worker_snapshot_subtracts_queued_audio_and_flush_orders_immediate_queries() {
    let state = Arc::new(Mutex::new(Captured::default()));
    let mut runtime = AudioRuntime::start(
        Box::new(Capture(state.clone())),
        Box::new(|_| Ok(Some(pcm(&[1000; 4410])))),
    )
    .unwrap();
    runtime.submit(event(Source::Effect(1), 0)).unwrap();
    runtime.flush().unwrap();
    assert_eq!(
        runtime.snapshot().unwrap().effect.unwrap().elapsed_frames,
        0
    );
    wait_for(|| state.lock().unwrap().queued == 2205);
    state.lock().unwrap().queued -= 441;
    runtime.flush().unwrap();
    assert_eq!(
        runtime.snapshot().unwrap().effect.unwrap().elapsed_frames,
        441
    );
    let mut stop = event(Source::Effect(1), 0);
    stop.action = Action::Stop;
    runtime.submit(stop).unwrap();
    runtime.flush().unwrap();
    assert!(runtime.snapshot().unwrap().effect.is_none());
    runtime.finish().unwrap();
}

#[test]
fn a_full_sink_retries_the_same_samples_and_cancellation_joins() {
    let state = Arc::new(Mutex::new(Captured {
        instant: true,
        blocked_writes: 3,
        ..Captured::default()
    }));
    let mut runtime = AudioRuntime::start(
        Box::new(Capture(state.clone())),
        Box::new(|_| Ok(Some(pcm(&[1000, 2000, -3000, -4000])))),
    )
    .unwrap();
    runtime.submit(event(Source::Effect(1), 1)).unwrap();
    wait_for(|| !state.lock().unwrap().frames.is_empty());
    runtime.finish().unwrap();
    assert_eq!(
        &state.lock().unwrap().frames[..4],
        &[[1000; 2], [2000; 2], [-3000; 2], [-4000; 2]]
    );
    assert!(runtime.submit(event(Source::Effect(1), 1)).is_err());
}

#[test]
fn worker_errors_are_reported_and_reset_the_sink() {
    let state = Arc::new(Mutex::new(Captured {
        fail: true,
        ..Captured::default()
    }));
    let mut runtime = AudioRuntime::start(
        Box::new(Capture(state.clone())),
        Box::new(|_| Ok(Some(pcm(&[1000; 500])))),
    )
    .unwrap();
    runtime.submit(event(Source::Effect(1), 1)).unwrap();
    wait_for(|| runtime.snapshot().is_err());
    assert_eq!(
        runtime.finish().unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert!(state.lock().unwrap().resets >= 2);
}

#[test]
fn a_missing_source_leaves_no_voice_and_preload_errors_reach_the_caller() {
    let state = Arc::new(Mutex::new(Captured::default()));
    let mut runtime =
        AudioRuntime::start(Box::new(Capture(state)), Box::new(|_| Ok(None))).unwrap();
    runtime.submit(event(Source::Cd(2), 0)).unwrap();
    runtime.flush().unwrap();
    assert!(runtime.snapshot().unwrap().music.is_none());
    runtime.finish().unwrap();
    let state = Arc::new(Mutex::new(Captured::default()));
    let mut runtime = AudioRuntime::start(
        Box::new(Capture(state)),
        Box::new(|_| {
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "synthetic decode failure",
            ))
        }),
    )
    .unwrap();
    let mut preload = event(Source::Effect(1), 1);
    preload.action = Action::Preload;
    runtime.submit(preload).unwrap();
    wait_for(|| runtime.snapshot().is_err());
    assert_eq!(
        runtime.finish().unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
}

#[test]
fn eof_without_a_message_pump_keeps_the_logical_effect_active() {
    let state = Arc::new(Mutex::new(Captured {
        instant: true,
        ..Captured::default()
    }));
    let mut runtime = AudioRuntime::start(
        Box::new(Capture(state.clone())),
        Box::new(|_| Ok(Some(pcm(&[1000; 4])))),
    )
    .unwrap();
    runtime.submit(event(Source::Effect(1), 1)).unwrap();
    wait_for(|| state.lock().unwrap().frames.len() >= 441);
    runtime.flush().unwrap();
    let effect = runtime
        .snapshot()
        .unwrap()
        .effect
        .expect("physical EOF must wait for a DONE dispatch");
    assert_eq!(effect.elapsed_frames, 4);
    assert_eq!(state.lock().unwrap().sources.len(), 1);
    runtime.finish().unwrap();
}

#[test]
fn an_effect_is_not_rewritten_at_eof_before_a_message_pump() {
    let state = Arc::new(Mutex::new(Captured {
        instant: true,
        ..Captured::default()
    }));
    let mut runtime = AudioRuntime::start(
        Box::new(Capture(state.clone())),
        Box::new(|_| Ok(Some(pcm(&[1000; 4])))),
    )
    .unwrap();
    runtime.submit(event(Source::Effect(1), 2)).unwrap();
    wait_for(|| state.lock().unwrap().frames.len() >= 441);
    runtime.flush().unwrap();
    let writes = state.lock().unwrap().sources.len();
    assert_eq!(writes, 1, "a write needs a DONE dispatch");
    runtime.finish().unwrap();
}

#[test]
fn one_old_done_closes_a_replacement_and_preserves_its_reset_done_for_the_next_pump() {
    let state = Arc::new(Mutex::new(Captured::default()));
    let mut runtime = AudioRuntime::start(
        Box::new(Capture(state.clone())),
        Box::new(|_| Ok(Some(pcm(&[1000; 1000])))),
    )
    .unwrap();
    runtime.submit(event(Source::Effect(1), 1)).unwrap();
    runtime.flush().unwrap();
    runtime.pump(0).unwrap(); // The first SP handler dispatches its OPEN.
    runtime.prepare(event(Source::Effect(2), 1)).unwrap();
    runtime.submit(event(Source::Effect(2), 1)).unwrap();
    runtime.flush().unwrap();
    assert_eq!(
        runtime.snapshot().unwrap().effect.unwrap().source,
        Source::Effect(2)
    );
    runtime.pump(123).unwrap();
    assert!(runtime.snapshot().unwrap().effect.is_none());
    // Loading effect 3 filters CLOSE, preserving OPEN and DONE from effect 2.
    runtime.submit(event(Source::Effect(3), 1)).unwrap();
    runtime.flush().unwrap();
    assert!(runtime.snapshot().unwrap().effect.is_some());
    runtime.pump(123).unwrap();
    assert!(runtime.snapshot().unwrap().effect.is_some());
    runtime.pump(124).unwrap();
    assert!(runtime.snapshot().unwrap().effect.is_none());
    runtime.finish().unwrap();
}

#[test]
fn replacement_close_filter_keeps_an_older_open_before_the_reset_done() {
    let state = Arc::new(Mutex::new(Captured::default()));
    let mut runtime = AudioRuntime::start(
        Box::new(Capture(state)),
        Box::new(|_| Ok(Some(pcm(&[1000; 1000])))),
    )
    .unwrap();
    runtime.submit(event(Source::Effect(1), 1)).unwrap();
    runtime.flush().unwrap();
    runtime.prepare(event(Source::Effect(2), 1)).unwrap();
    runtime.submit(event(Source::Effect(2), 1)).unwrap();
    runtime.flush().unwrap();
    runtime.pump(100).unwrap();
    assert_eq!(
        runtime.snapshot().unwrap().effect.map(|voice| voice.source),
        Some(Source::Effect(2)),
        "the CLOSE-only filter must leave the older OPEN before the reset DONE"
    );
    runtime.pump(200).unwrap();
    assert!(runtime.snapshot().unwrap().effect.is_none());
    runtime.finish().unwrap();
}

#[test]
fn failed_load_and_repeated_preparation_do_not_close_the_same_device_twice() {
    let state = Arc::new(Mutex::new(Captured::default()));
    let mut runtime = AudioRuntime::start(
        Box::new(Capture(state.clone())),
        Box::new(|source| Ok((source != Source::Effect(2)).then(|| pcm(&[1000; 1000])))),
    )
    .unwrap();
    runtime.submit(event(Source::Effect(1), 1)).unwrap();
    runtime.flush().unwrap();
    runtime.pump(0).unwrap(); // OPEN does not set the native ready flag.
    runtime.prepare(event(Source::Effect(2), 1)).unwrap();
    runtime.prepare(event(Source::Effect(2), 1)).unwrap();
    runtime.submit(event(Source::Effect(2), 1)).unwrap();
    runtime.flush().unwrap();
    assert_eq!(
        runtime.snapshot().unwrap().effect.unwrap().source,
        Source::Effect(1),
        "a failed replacement load retains the old logical active flag"
    );
    runtime.pump(100).unwrap(); // The reset DONE closes the stale logical voice.
    assert!(runtime.snapshot().unwrap().effect.is_none());
    runtime.pump(200).unwrap(); // Exactly one physical CLOSE remains.

    runtime.submit(event(Source::Effect(3), 1)).unwrap();
    runtime.flush().unwrap();
    wait_for(|| state.lock().unwrap().queued == 2205);
    state.lock().unwrap().queued = 0;
    runtime.flush().unwrap();
    runtime.pump(300).unwrap(); // OPEN of voice 3, with no duplicate old CLOSE.
    assert!(runtime.snapshot().unwrap().effect.is_some());
    runtime.pump(400).unwrap();
    assert!(
        runtime.snapshot().unwrap().effect.is_none(),
        "repeated prepare must not leave extra CLOSE messages ahead of this DONE"
    );
    runtime.finish().unwrap();
}

#[test]
fn an_open_message_occupies_one_pump_before_a_natural_done() {
    let state = Arc::new(Mutex::new(Captured {
        instant: true,
        ..Captured::default()
    }));
    let mut runtime = AudioRuntime::start(
        Box::new(Capture(state.clone())),
        Box::new(|_| Ok(Some(pcm(&[1000; 4])))),
    )
    .unwrap();
    runtime.submit(event(Source::Effect(1), 1)).unwrap();
    wait_for(|| state.lock().unwrap().frames.len() >= 441);
    runtime.flush().unwrap();
    runtime.pump(100).unwrap();
    assert!(
        runtime.snapshot().unwrap().effect.is_some(),
        "WOM_OPEN must occupy this dispatch before the queued natural DONE"
    );
    runtime.pump(200).unwrap();
    assert!(runtime.snapshot().unwrap().effect.is_none());
    runtime.finish().unwrap();
}

#[test]
fn an_open_only_queue_is_dispatched_before_the_buffer_is_returned() {
    let state = Arc::new(Mutex::new(Captured::default()));
    let mut runtime = AudioRuntime::start(
        Box::new(Capture(state.clone())),
        Box::new(|_| Ok(Some(pcm(&[1000; 1000])))),
    )
    .unwrap();
    runtime.submit(event(Source::Effect(1), 1)).unwrap();
    runtime.flush().unwrap();
    wait_for(|| state.lock().unwrap().queued == 2205);
    runtime.pump(100).unwrap(); // No DONE exists yet, but OPEN must dispatch.
    assert!(runtime.snapshot().unwrap().effect.is_some());
    state.lock().unwrap().queued = 0;
    runtime.flush().unwrap();
    runtime.pump(200).unwrap();
    assert!(
        runtime.snapshot().unwrap().effect.is_none(),
        "the earlier OPEN-only pump must leave DONE at the queue head"
    );
    runtime.finish().unwrap();
}

#[test]
fn an_open_between_two_done_messages_preserves_the_next_three_voice_replacement() {
    let state = Arc::new(Mutex::new(Captured::default()));
    let mut runtime = AudioRuntime::start(
        Box::new(Capture(state)),
        Box::new(|_| Ok(Some(pcm(&[1000; 1000])))),
    )
    .unwrap();
    runtime.submit(event(Source::Effect(1), 1)).unwrap();
    runtime.flush().unwrap();
    runtime.pump(0).unwrap(); // The first SP handler dispatches its OPEN.
    runtime.submit(event(Source::Effect(2), 1)).unwrap();
    runtime.flush().unwrap();
    runtime.pump(100).unwrap();
    assert!(runtime.snapshot().unwrap().effect.is_none());
    // The old DONE closed voice 2 and posted another DONE behind its OPEN.
    // This unrelated handler dispatches only OPEN, leaving that DONE pending.
    runtime.pump(200).unwrap();
    runtime.submit(event(Source::Effect(3), 1)).unwrap();
    runtime.flush().unwrap();
    assert!(runtime.snapshot().unwrap().effect.is_some());
    runtime.pump(300).unwrap();
    assert!(
        runtime.snapshot().unwrap().effect.is_none(),
        "voice 2's DONE must survive the intervening OPEN dispatch"
    );
    runtime.finish().unwrap();
}

#[test]
fn a_stale_done_decrements_the_new_count_but_a_busy_write_does_not_restart_it() {
    let state = Arc::new(Mutex::new(Captured::default()));
    let mut runtime = AudioRuntime::start(
        Box::new(Capture(state.clone())),
        Box::new(|_| Ok(Some(pcm(&[1000; 1000])))),
    )
    .unwrap();
    runtime.submit(event(Source::Effect(1), 1)).unwrap();
    runtime.flush().unwrap();
    runtime.pump(0).unwrap(); // The first SP handler dispatches its OPEN.
    runtime.prepare(event(Source::Effect(2), 2)).unwrap();
    runtime.submit(event(Source::Effect(2), 2)).unwrap();
    runtime.flush().unwrap();
    wait_for(|| state.lock().unwrap().queued == 2205);
    let before = {
        let state = state.lock().unwrap();
        (state.resets, state.frames.len())
    };
    runtime.pump(123).unwrap();
    let snapshot = runtime.snapshot().unwrap().effect.unwrap();
    assert_eq!(snapshot.remaining_repeats, Some(1));
    assert_eq!(snapshot.elapsed_frames, 0);
    let after = {
        let state = state.lock().unwrap();
        (
            state.resets,
            state.frames.len(),
            state.write_results.last().unwrap().1,
        )
    };
    assert_eq!(after, (before.0, before.1, false));
    state.lock().unwrap().queued = 0;
    runtime.flush().unwrap();
    assert!(runtime.snapshot().unwrap().effect.is_some());
    runtime.pump(123).unwrap(); // OPEN precedes the physical DONE of voice 2.
    assert!(runtime.snapshot().unwrap().effect.is_some());
    runtime.pump(123).unwrap();
    assert!(runtime.snapshot().unwrap().effect.is_none());
    runtime.finish().unwrap();
}

#[test]
fn eof_positions_freeze_until_pump_and_successful_rewrites_accumulate_consumed_samples() {
    let state = Arc::new(Mutex::new(Captured {
        instant: true,
        ..Captured::default()
    }));
    let mut runtime = AudioRuntime::start(
        Box::new(Capture(state.clone())),
        Box::new(|_| Ok(Some(pcm(&[1000; 4])))),
    )
    .unwrap();
    runtime.submit(event(Source::Effect(1), 0)).unwrap();
    wait_for(|| state.lock().unwrap().frames.len() >= 441);
    runtime.flush().unwrap();
    assert_eq!(
        runtime.snapshot().unwrap().effect.unwrap().elapsed_frames,
        4
    );
    runtime.flush().unwrap();
    assert_eq!(
        runtime.snapshot().unwrap().effect.unwrap().elapsed_frames,
        4
    );
    runtime.pump(100).unwrap(); // OPEN consumes one ordinary dispatch.
    runtime.pump(123).unwrap();
    wait_for(|| state.lock().unwrap().sources.len() >= 2);
    runtime.flush().unwrap();
    assert_eq!(
        runtime.snapshot().unwrap().effect.unwrap().elapsed_frames,
        8
    );
    assert_eq!(
        runtime
            .snapshot()
            .unwrap()
            .effect
            .unwrap()
            .remaining_repeats,
        None
    );
    runtime.finish().unwrap();
}

#[test]
fn effect_rewrites_keep_the_existing_fade_gain_and_deadline() {
    let state = Arc::new(Mutex::new(Captured::default()));
    let mut runtime = AudioRuntime::start(
        Box::new(Capture(state.clone())),
        Box::new(|_| Ok(Some(pcm(&[10000; 441])))),
    )
    .unwrap();
    runtime.submit(event(Source::Effect(1), 3)).unwrap();
    runtime.flush().unwrap();
    wait_for(|| state.lock().unwrap().queued == 2205);
    runtime.pump(0).unwrap(); // OPEN, before any samples have been consumed.
    let mut fade = event(Source::Effect(1), 3);
    fade.action = Action::Fade;
    fade.command = opcode(b"ST");
    fade.fade_ms = 100;
    runtime.submit(fade).unwrap();
    runtime.flush().unwrap();
    wait_for(|| state.lock().unwrap().queued == 2205);

    // Consume 50 ms, then dispatch the first pass's physical completion.
    let second_start = state.lock().unwrap().frames.len();
    state.lock().unwrap().queued = 0;
    runtime.flush().unwrap();
    runtime.pump(50).unwrap();
    wait_for(|| state.lock().unwrap().queued == 2205);
    let second_first = state.lock().unwrap().frames[second_start];
    assert_eq!(
        second_first, [4999; 2],
        "the accepted second write must emit PCM at the existing 50 ms fade gain"
    );

    // The same fade expires at 100 ms; another accepted write cannot extend it.
    let third_start = state.lock().unwrap().frames.len();
    state.lock().unwrap().queued = 0;
    runtime.flush().unwrap();
    runtime.pump(100).unwrap();
    wait_for(|| state.lock().unwrap().queued == 2205);
    let third_first = state.lock().unwrap().frames[third_start];
    assert_eq!(
        third_first, [0; 2],
        "a rewrite must retain the fade deadline"
    );
    let accepted = state
        .lock()
        .unwrap()
        .write_results
        .iter()
        .filter(|(_, accepted)| *accepted)
        .count();
    assert_eq!(accepted, 3);
    runtime.finish().unwrap();
}

#[test]
fn resetting_the_mixed_queue_for_volume_does_not_post_an_effect_done() {
    let state = Arc::new(Mutex::new(Captured::default()));
    let mut runtime = AudioRuntime::start(
        Box::new(Capture(state.clone())),
        Box::new(|_| Ok(Some(pcm(&[1000; 10000])))),
    )
    .unwrap();
    runtime.submit(event(Source::Effect(1), 1)).unwrap();
    runtime.flush().unwrap();
    let mut volume = event(Source::Effect(1), 1);
    volume.action = Action::Volume;
    volume.command = opcode(b"SV");
    runtime.submit(volume).unwrap();
    runtime.flush().unwrap();
    runtime.pump(123).unwrap();
    assert!(runtime.snapshot().unwrap().effect.is_some());
    let count = state.lock().unwrap().sources.len();
    assert_eq!(count, 1);
    runtime.finish().unwrap();
}

#[test]
fn repeat_and_end_events_use_dispatch_time_instead_of_the_eof_time() {
    let state = Arc::new(Mutex::new(Captured {
        instant: true,
        ..Captured::default()
    }));
    let mut runtime = AudioRuntime::start(
        Box::new(Capture(state.clone())),
        Box::new(|_| Ok(Some(pcm(&[1000; 4])))),
    )
    .unwrap();
    runtime.submit(event(Source::Effect(1), 2)).unwrap();
    wait_for(|| state.lock().unwrap().frames.len() >= 441);
    runtime.flush().unwrap();
    runtime.pump(100).unwrap(); // OPEN is not a completion callback.
    runtime.pump(700).unwrap();
    runtime.flush().unwrap();
    runtime.pump(900).unwrap();
    let timestamps: Vec<_> = state
        .lock()
        .unwrap()
        .events
        .iter()
        .filter(|event| matches!(event.action, Action::Repeat | Action::End))
        .map(|event| (event.action, event.milliseconds))
        .collect();
    assert_eq!(timestamps, [(Action::Repeat, 700), (Action::End, 900)]);
    runtime.finish().unwrap();
}

#[test]
fn an_empty_notification_pump_does_not_wait_for_an_unrelated_loader() {
    let state = Arc::new(Mutex::new(Captured::default()));
    let (entered, waiting) = std::sync::mpsc::sync_channel(1);
    let (release, gate) = std::sync::mpsc::sync_channel(1);
    let mut runtime = AudioRuntime::start(
        Box::new(Capture(state)),
        Box::new(move |_| {
            entered.send(()).unwrap();
            gate.recv()
                .map_err(|_| io::Error::other("loader gate closed"))?;
            Ok(Some(pcm(&[1000; 4])))
        }),
    )
    .unwrap();
    runtime.submit(event(Source::Effect(1), 1)).unwrap();
    waiting.recv_timeout(Duration::from_secs(2)).unwrap();
    let (done, answer) = std::sync::mpsc::sync_channel(1);
    let pumping = thread::spawn(move || {
        let result = runtime.pump(100);
        done.send(result).unwrap();
        runtime
    });
    let observed = answer.recv_timeout(Duration::from_millis(200));
    release.send(()).unwrap();
    let mut runtime = pumping.join().unwrap();
    runtime.finish().unwrap();
    assert!(
        observed.is_ok(),
        "an empty notification queue waited for source I/O"
    );
    observed.unwrap().unwrap();
}
