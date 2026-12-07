use system35_core::sco::{ExecutablePage, Opcode};
use system35_core::vm::audio::{Action, Source, SourceInfo, Trace};
use system35_core::vm::{ErrorKind, Event, Host, Vm};

struct AudioHost {
    ticks: u32,
    found: bool,
    traces: Vec<Trace>,
    loads: Vec<Source>,
    live: bool,
    playing: bool,
    frames: u64,
    operations: Vec<&'static str>,
    pumps: Vec<(system35_core::vm::Location, u64)>,
    pump_error: bool,
}

impl Default for AudioHost {
    fn default() -> Self {
        Self {
            ticks: 0,
            found: true,
            traces: Vec::new(),
            loads: Vec::new(),
            live: false,
            playing: false,
            frames: 10,
            operations: Vec::new(),
            pumps: Vec::new(),
            pump_error: false,
        }
    }
}

impl Host for AudioHost {
    fn audio_pump(
        &mut self,
        location: system35_core::vm::Location,
        milliseconds: u64,
    ) -> Result<(), ErrorKind> {
        self.pumps.push((location, milliseconds));
        if self.pump_error {
            Err(ErrorKind::HostUnavailable("audio messages"))
        } else {
            Ok(())
        }
    }
    fn command(&mut self, _: Opcode, _: &[u16], _: Option<&[u8]>) {}
    fn ticks(&self) -> u32 {
        self.ticks
    }
    fn advance(&mut self, milliseconds: u32) {
        self.ticks = self.ticks.wrapping_add(milliseconds);
    }
    fn random(&mut self, _: u16) -> u16 {
        1
    }
    fn audio_source(&mut self, source: Source) -> Result<Option<SourceInfo>, ErrorKind> {
        self.operations.push("load");
        self.loads.push(source);
        Ok(self.found.then_some(SourceInfo {
            sample_rate: 1000,
            channels: 1,
            bits_per_sample: 8,
            frames: self.frames,
        }))
    }
    fn audio_trace(&mut self, trace: &Trace) {
        if trace.action == Action::Play {
            self.playing = true;
        }
        self.traces.push(*trace);
    }
    fn audio_prepare(&mut self, _: &Trace) -> Result<(), ErrorKind> {
        self.operations.push("prepare");
        Ok(())
    }
    fn audio_status(&mut self) -> Result<Option<system35_core::vm::audio::LiveStatus>, ErrorKind> {
        use system35_core::vm::audio::{LiveStatus, MusicStatus};
        Ok(self.live.then_some(LiveStatus {
            music: self.playing.then_some(MusicStatus {
                physical_track: 2,
                position_75hz: 0,
                remaining_repeats: Some(1),
            }),
            effect_elapsed_ms: None,
        }))
    }
}

fn page(body: &[u8]) -> Vec<u8> {
    let mut bytes = b"S350".to_vec();
    bytes.extend(32u32.to_le_bytes());
    bytes.extend((32 + body.len() as u32).to_le_bytes());
    bytes.extend(0u32.to_le_bytes());
    bytes.resize(32, 0);
    bytes.extend(body);
    bytes
}

fn run(body: &[u8], host: &mut AudioHost) -> Vm {
    let bytes = page(body);
    let page = ExecutablePage::decode(&bytes).unwrap();
    let mut vm = Vm::new(100).unwrap();
    while vm.step(&page, host).unwrap() != Event::Halt {}
    vm
}

#[test]
fn ss_uses_physical_track_plus_one_and_retains_identical_requests() {
    let mut host = AudioHost::default();
    let vm = run(b"SS\x42\x7fSS\x42\x7fSR\x49\x7f\x8a\x7fZZ\0", &mut host);
    assert_eq!(host.loads, [Source::Cd(3)]);
    assert_eq!(
        host.traces.iter().map(|t| t.action).collect::<Vec<_>>(),
        [Action::Play, Action::Stored, Action::Query]
    );
    assert_eq!(host.traces[0].milliseconds, 1);
    assert_eq!(
        (vm.variable(10).unwrap(), vm.variable(11).unwrap()),
        (2, 65535)
    );
    assert_eq!((vm.variable(12).unwrap(), vm.variable(13).unwrap()), (0, 0));
    assert_eq!(vm.audio().music, 2);
    assert_eq!(
        vm.coverage()
            .commands
            .iter()
            .map(|c| c.stubbed)
            .sum::<u64>(),
        0
    );
}

#[test]
fn no_disc_keeps_the_requested_music_and_position_is_all_999() {
    let mut host = AudioHost {
        found: false,
        ..AudioHost::default()
    };
    let vm = run(
        b"SL\x43\x7fSS\x45\x7fSC\x8a\x7fSR\x40\x7f\x94\x7fZZ\0",
        &mut host,
    );
    for at in 10..14 {
        assert_eq!(vm.variable(at).unwrap(), 999);
    }
    assert_eq!(vm.variable(20).unwrap(), 5);
    assert_eq!(vm.variable(21).unwrap(), 3);
    assert!(!host.traces[1].available);
}

#[test]
fn sl_counts_total_plays_and_zero_repeats_forever() {
    for (repeats, active) in [(0, true), (1, false), (2, false)] {
        let mut host = AudioHost::default();
        let body = [
            b'S',
            b'L',
            0x40 + repeats,
            0x7f,
            b'S',
            b'S',
            0x41,
            0x7f,
            b'Y',
            0x43,
            0x7f,
            0x42,
            0x7f,
            b'Z',
            b'Z',
            0,
        ];
        let vm = run(&body, &mut host);
        assert_eq!(vm.audio().music_voice.is_some(), active);
        assert_eq!(vm.audio().music, if active { 1 } else { 0 });
        assert_eq!(vm.audio().music_repeats, -1);
    }
}

#[test]
fn a_previous_reset_message_decrements_the_replacement_and_preserves_variable_zero() {
    let mut host = AudioHost::default();
    let vm = run(
        b"!\x80\x49\x7fSP\x41\x7f\x40\x7fSP\x42\x7f\x43\x7fSU\x8a\x7f\x8b\x7fZZ\0",
        &mut host,
    );
    assert_eq!(host.loads, [Source::Effect(1), Source::Effect(2)]);
    // The old DONE acts on the current globals. Its busy rewrite is rejected,
    // but the native callback already decremented the replacement's count.
    assert_eq!(vm.audio().effect_voice.unwrap().repeats, 2);
    assert!(
        host.traces
            .iter()
            .any(|trace| trace.action == Action::Repeat)
    );
    assert_eq!(vm.variable(0).unwrap(), 9);
    assert_eq!(vm.variable(10).unwrap(), 1);
    assert_eq!(vm.variable(11).unwrap(), 1);
}

#[test]
fn sp_finite_and_infinite_loops_progress_across_clock_wrap() {
    for repeats in [0, 1, 2] {
        let mut host = AudioHost {
            ticks: u32::MAX - 5,
            ..AudioHost::default()
        };
        let body = [
            b'S',
            b'P',
            0x41,
            0x7f,
            0x40 + repeats,
            0x7f,
            b'Y',
            0x43,
            0x7f,
            0x42,
            0x7f,
            b'S',
            b'U',
            0x8a,
            0x7f,
            0x8b,
            0x7f,
            b'Z',
            b'Z',
            0,
        ];
        let vm = run(&body, &mut host);
        assert_eq!(vm.variable(10).unwrap(), u16::from(repeats == 0));
        assert_eq!(vm.audio().effect_voice.is_some(), repeats == 0);
        if repeats == 0 {
            assert_eq!(vm.variable(11).unwrap(), 35);
        }
        assert!(host.traces.iter().any(|t| t.action
            == if repeats == 0 {
                Action::Repeat
            } else {
                Action::End
            }));
    }
}

#[test]
fn sm_preloads_and_sq_uses_a_separate_stereo_source() {
    let mut host = AudioHost::default();
    let vm = run(b"SM\x43\x7fSQ\x41\x7f\x42\x7f\x42\x7fZZ\0", &mut host);
    assert_eq!(host.loads, [Source::Effect(3), Source::Stereo(1, 2)]);
    assert_eq!(host.traces[0].action, Action::Preload);
    assert_eq!(
        vm.audio().effect_voice.unwrap().source,
        Source::Stereo(1, 2)
    );
}

#[test]
fn sf_stops_music_and_resets_repeat_state_both_modes() {
    for mode in [0, 1] {
        let mut host = AudioHost::default();
        let body = [
            b'S', b'L', 0x42, 0x7f, b'S', b'S', 0x41, 0x7f, b'S', b'F', mode, b'Z', b'Z', 0,
        ];
        let vm = run(&body, &mut host);
        assert_eq!(vm.audio().music, 0);
        assert_eq!(vm.audio().music_repeats, -1);
        assert_eq!(vm.audio().music_voice, None);
        assert_eq!(host.traces.last().unwrap().fade_ms, 0);
    }
}

#[test]
fn capability_queries_and_si_write_the_native_results() {
    let mut host = AudioHost::default();
    let vm = run(
        b"SO\x8a\x7fSW\x94\x7f\x42\x7f\x56\x7f\x50\x7fSW\x95\x7f\x43\x7f\x56\x7f\x50\x7fSI\x02ZZ\0",
        &mut host,
    );
    assert_eq!((vm.variable(10).unwrap(), vm.variable(11).unwrap()), (2, 3));
    for at in 12..16 {
        assert_eq!(vm.variable(at).unwrap(), 0);
    }
    assert_eq!(vm.variable(20).unwrap(), 2);
    assert_eq!(vm.variable(21).unwrap(), 0);
    assert_eq!(vm.variable(0).unwrap(), 1);
}

#[test]
fn sa_keeps_configuration_and_mv_only_stores_its_word() {
    let mut host = AudioHost::default();
    let vm = run(
        b"SA\0\x42\x7fSA\x01\x43\x7fSA\x02\x44\x7fMV\x49\x7fZZ\0",
        &mut host,
    );
    assert_eq!(
        (
            vm.audio().cache_kib,
            vm.audio().stereo_kib,
            vm.audio().cache_slots
        ),
        (2, 3, 4)
    );
    assert_eq!(vm.audio().movie_volume, 9);
}

#[test]
fn volume_getter_keeps_the_native_asymmetric_sum() {
    let mut host = AudioHost::default();
    let vm = run(
        b"SV\x43\x7f\x46\x7fSV\x41\x7f\x44\x7fSV\x47\x7f\x8a\x7fZZ\0",
        &mut host,
    );
    assert_eq!(vm.audio().volume, [4 * 257, 6 * 257]);
    assert_eq!(vm.variable(10).unwrap(), 8);
}

#[test]
fn st_waits_for_its_duration_even_when_the_voice_ends_during_the_fade() {
    let mut host = AudioHost::default();
    let vm = run(b"SP\x41\x7f\x41\x7fST\x42\x7fZZ\0", &mut host);
    assert_eq!(vm.audio().effect_voice, None);
    assert_eq!(host.ticks, 203);
    let fade = host
        .traces
        .iter()
        .find(|t| t.action == Action::Fade)
        .unwrap();
    assert_eq!(fade.fade_ms, 200);
    assert_eq!(host.traces.last().unwrap().action, Action::Stop);
    let mut host = AudioHost::default();
    run(b"ST\x42\x7fZZ\0", &mut host);
    assert_eq!(host.ticks, 2);
}

#[test]
fn native_default_selectors_do_not_overwrite_state_or_variable_zero() {
    let mut host = AudioHost::default();
    let vm = run(b"!\x80\x49\x7fSI\xffSF\xffSA\xff\x45\x7fZZ\0", &mut host);
    assert_eq!(vm.variable(0).unwrap(), 9);
    assert_eq!(vm.audio().cache_kib, 0);
}

#[test]
fn fade_swaps_channels_truncates_each_dword_product_and_restores_at_end() {
    use system35_core::vm::audio::fade_volume;
    assert_eq!(fade_volume([1000, 2000], 100, 0), [2000, 1000]);
    assert_eq!(fade_volume([1000, 2000], 100, 25), [1500, 750]);
    assert_eq!(fade_volume([1000, 2000], 100, 99), [20, 10]);
    assert_eq!(fade_volume([1000, 2000], 100, 100), [1000, 2000]);
    assert_eq!(fade_volume([1000, 2000], 0, 0), [1000, 2000]);
    // 100000*65535 wraps to 2_258_532_704 before division by 100000.
    assert_eq!(fade_volume([65535; 2], 100000, 0), [22585; 2]);
}

#[test]
fn live_queries_use_consumed_frames_and_preserve_the_requested_music_number() {
    use system35_core::vm::audio::{LiveStatus, MusicStatus};
    struct Live(AudioHost);
    impl Host for Live {
        fn command(&mut self, _: Opcode, _: &[u16], _: Option<&[u8]>) {}
        fn ticks(&self) -> u32 {
            self.0.ticks()
        }
        fn advance(&mut self, ms: u32) {
            self.0.advance(ms);
        }
        fn random(&mut self, _: u16) -> u16 {
            1
        }
        fn audio_source(&mut self, source: Source) -> Result<Option<SourceInfo>, ErrorKind> {
            self.0.audio_source(source)
        }
        fn audio_status(&mut self) -> Result<Option<LiveStatus>, ErrorKind> {
            Ok(Some(LiveStatus {
                music: Some(MusicStatus {
                    physical_track: 5,
                    position_75hz: 91,
                    remaining_repeats: Some(2),
                }),
                effect_elapsed_ms: Some(70000),
            }))
        }
    }
    let bytes = page(b"SS\x41\x7fSC\x8a\x7fSR\x40\x7f\x94\x7fSU\x9e\x7f\x9e\x7fZZ\0");
    let decoded = ExecutablePage::decode(&bytes).unwrap();
    let mut vm = Vm::new(100).unwrap();
    let mut host = Live(AudioHost::default());
    while vm.step(&decoded, &mut host).unwrap() != Event::Halt {}
    assert_eq!(
        (10..14)
            .map(|at| vm.variable(at).unwrap())
            .collect::<Vec<_>>(),
        [4, 0, 1, 16]
    );
    assert_eq!((vm.variable(20).unwrap(), vm.variable(21).unwrap()), (1, 2));
    assert_eq!(vm.variable(30).unwrap(), 70000_u32 as u16);
}

#[test]
fn a_consumed_voice_prevents_restart_while_output_trails_the_vm_clock() {
    use system35_core::vm::audio::{LiveStatus, MusicStatus};
    struct Live {
        clock: AudioHost,
        playing: bool,
    }
    impl Host for Live {
        fn command(&mut self, _: Opcode, _: &[u16], _: Option<&[u8]>) {}
        fn ticks(&self) -> u32 {
            self.clock.ticks()
        }
        fn advance(&mut self, ms: u32) {
            self.clock.advance(ms);
        }
        fn random(&mut self, _: u16) -> u16 {
            1
        }
        fn audio_source(&mut self, source: Source) -> Result<Option<SourceInfo>, ErrorKind> {
            self.clock.audio_source(source)
        }
        fn audio_trace(&mut self, trace: &Trace) {
            if trace.action == Action::Play {
                self.playing = true;
            }
            self.clock.audio_trace(trace);
        }
        fn audio_status(&mut self) -> Result<Option<LiveStatus>, ErrorKind> {
            Ok(Some(LiveStatus {
                music: self.playing.then_some(MusicStatus {
                    physical_track: 2,
                    position_75hz: 0,
                    remaining_repeats: Some(1),
                }),
                effect_elapsed_ms: None,
            }))
        }
    }
    let bytes = page(b"SL\x41\x7fSS\x41\x7fY\x43\x7f\x41\x7fSS\x41\x7fZZ\0");
    let decoded = ExecutablePage::decode(&bytes).unwrap();
    let mut vm = Vm::new(100).unwrap();
    let mut host = Live {
        clock: AudioHost::default(),
        playing: false,
    };
    while vm.step(&decoded, &mut host).unwrap() != Event::Halt {}
    assert_eq!(host.clock.loads, [Source::Cd(2)]);
    let last = host.clock.traces.last().unwrap();
    assert_eq!((last.action, last.available), (Action::Stored, true));
}

#[test]
fn queued_music_keeps_its_source_request_and_new_repeat_setting() {
    let mut host = AudioHost {
        live: true,
        ..AudioHost::default()
    };
    let vm = run(
        b"SL\x41\x7fSS\x01\x01\x7fY\x43\x7f\x41\x7fSR\x40\x7f\x94\x7fSL\x43\x7fZZ\0",
        &mut host,
    );
    assert_eq!(vm.variable(20).unwrap(), 257);
    assert_eq!(vm.audio().music, 257);
    assert!(!host.traces.iter().any(|trace| trace.action == Action::End));
    let last = host.traces.last().unwrap();
    assert_eq!((last.source, last.repeats), (Some(Source::Cd(2)), 3));
}

#[test]
fn sc_reports_the_physical_track_while_sr_keeps_the_complete_request() {
    let mut host = AudioHost::default();
    let vm = run(b"SS\x01\x01\x7fSC\x8a\x7fSR\x40\x7f\x94\x7fZZ\0", &mut host);
    assert_eq!(host.loads, [Source::Cd(2)]);
    assert_eq!(vm.variable(10).unwrap(), 1);
    assert_eq!(vm.variable(20).unwrap(), 257);
}

#[test]
fn a_clock_jump_reports_each_repeat_before_the_final_end() {
    let mut host = AudioHost::default();
    run(b"SL\x43\x7fSS\x41\x7fY\x43\x7f\x42\x7fZZ\0", &mut host);
    let events: Vec<_> = host
        .traces
        .iter()
        .filter(|trace| matches!(trace.action, Action::Play | Action::Repeat | Action::End))
        .map(|trace| (trace.action, trace.milliseconds, trace.repeats))
        .collect();
    assert_eq!(
        events,
        [
            (Action::Play, 2, 3),
            (Action::Repeat, 12, 2),
            (Action::Repeat, 22, 1),
            (Action::End, 32, 0)
        ]
    );
}

#[test]
fn an_excessive_infinite_notification_burst_returns_a_bounded_error() {
    let bytes = page(b"SP\x41\x7f\x40\x7fY\x43\x7f\x27\x12\x7fZZ\0");
    // A one-millisecond voice would otherwise emit over 65,536 callbacks.
    let decoded = ExecutablePage::decode(&bytes).unwrap();
    let mut vm = Vm::new(100).unwrap();
    let mut host = AudioHost {
        frames: 1,
        ..AudioHost::default()
    };
    let error = loop {
        if let Err(error) = vm.step(&decoded, &mut host) {
            break error;
        }
    };
    assert_eq!(error.kind, ErrorKind::Bounds("audio notification burst"));
    assert_eq!(host.traces.len(), 65_537);
}

#[test]
fn a_reset_message_can_close_the_next_single_play_effect() {
    let mut host = AudioHost::default();
    let vm = run(
        b"SP\x41\x7f\x40\x7fSP\x42\x7f\x41\x7fSU\x8a\x7f\x8b\x7fZZ\0",
        &mut host,
    );
    assert!(vm.audio().effect_voice.is_none());
    assert_eq!((vm.variable(10).unwrap(), vm.variable(11).unwrap()), (0, 0));
    let end = host
        .traces
        .iter()
        .find(|trace| trace.action == Action::End)
        .unwrap();
    assert_eq!((end.source, end.milliseconds), (Some(Source::Effect(2)), 2));
}

#[test]
fn physical_eof_waits_for_the_next_handler_pump_and_freezes_elapsed_time() {
    let bytes = page(b"SP\x41\x7f\x41\x7fSU\x8a\x7f\x8b\x7fSU\x8c\x7f\x8d\x7fZZ\0");
    let page = ExecutablePage::decode(&bytes).unwrap();
    let mut host = AudioHost::default();
    let mut vm = Vm::new(100).unwrap();
    vm.step(&page, &mut host).unwrap();
    host.advance(1000);
    vm.step(&page, &mut host).unwrap();
    // SU samples logical active before its epilogue dispatches the DONE.
    assert_eq!(
        (vm.variable(10).unwrap(), vm.variable(11).unwrap()),
        (1, 10)
    );
    assert!(vm.audio().effect_voice.is_none());
    vm.step(&page, &mut host).unwrap();
    assert_eq!((vm.variable(12).unwrap(), vm.variable(13).unwrap()), (0, 0));
}

#[test]
fn a_clock_jump_returns_one_effect_buffer_without_catching_up_unwritten_repeats() {
    let bytes = page(b"SP\x41\x7f\x43\x7fSU\x8a\x7f\x8b\x7fZZ\0");
    let page = ExecutablePage::decode(&bytes).unwrap();
    let mut host = AudioHost::default();
    let mut vm = Vm::new(100).unwrap();
    vm.step(&page, &mut host).unwrap();
    host.advance(1000);
    vm.step(&page, &mut host).unwrap();
    assert_eq!(
        (vm.variable(10).unwrap(), vm.variable(11).unwrap()),
        (1, 10)
    );
    assert_eq!(vm.audio().effect_voice.unwrap().repeats, 2);
    assert_eq!(
        host.traces
            .iter()
            .filter(|trace| trace.action == Action::Repeat)
            .count(),
        1
    );
}

#[test]
fn replacement_preparation_precedes_metadata_but_preload_does_not_cut_a_voice() {
    let mut host = AudioHost::default();
    run(
        b"SP\x41\x7f\x40\x7fSM\x42\x7fSQ\x41\x7f\x42\x7f\x41\x7fSS\x41\x7fSS\x41\x7fZZ\0",
        &mut host,
    );
    assert_eq!(
        host.operations,
        [
            "prepare", "load", "load", "prepare", "load", "prepare", "load"
        ]
    );
}

#[test]
fn completed_handlers_pump_once_but_scanner_and_message_flush_events_do_not() {
    let mut host = AudioHost::default();
    run(b"MV\x41\x7f\x82\xa0MV\x42\x7fZZ\0", &mut host);
    assert_eq!(host.pumps.len(), 2);
    assert_eq!(host.pumps[0].0.offset, 32);
    assert_eq!(host.pumps[1].0.offset, 38);
    assert_eq!(host.pumps.iter().map(|p| p.1).collect::<Vec<_>>(), [1, 3]);
}

#[test]
fn inline_number_and_string_handlers_pump_before_the_message_is_flushed() {
    let mut host = AudioHost::default();
    run(
        b"MS\x41\x7fA:H\x02\x4c\x7fX\x41\x7fMV\x41\x7fZZ\0",
        &mut host,
    );
    assert_eq!(
        host.pumps
            .iter()
            .map(|pump| pump.0.offset)
            .collect::<Vec<_>>(),
        [32, 38, 42, 45]
    );
}

#[test]
fn an_inline_number_handler_dispatches_an_already_returned_effect_before_su() {
    let bytes = page(b"SP\x41\x7f\x41\x7fH\x02\x4c\x7fSU\x8a\x7f\x8b\x7fZZ\0");
    let page = ExecutablePage::decode(&bytes).unwrap();
    let mut host = AudioHost::default();
    let mut vm = Vm::new(100).unwrap();
    vm.step(&page, &mut host).unwrap();
    host.advance(1000);
    while vm.step(&page, &mut host).unwrap() != Event::Halt {}
    assert_eq!((vm.variable(10).unwrap(), vm.variable(11).unwrap()), (0, 0));
}

#[test]
fn a_choice_pumps_its_epilogue_only_after_the_answer_and_host_restoration() {
    let mut body = b"$".to_vec();
    body.extend(41_u32.to_le_bytes());
    body.extend(b"\x82\xa0$]ZZ\0");
    let bytes = page(&body);
    let page = ExecutablePage::decode(&bytes).unwrap();
    let mut vm = Vm::new(100).unwrap();
    let mut host = AudioHost::default();
    let before;
    loop {
        let count = host.pumps.len();
        if matches!(vm.step(&page, &mut host).unwrap(), Event::Choice { .. }) {
            before = count;
            break;
        }
    }
    assert_eq!(host.pumps.len(), before);
    assert!(matches!(
        vm.step(&page, &mut host).unwrap(),
        Event::Choice { .. }
    ));
    assert_eq!(host.pumps.len(), before);
    vm.choose(1).unwrap();
    vm.settle(&mut host).unwrap();
    assert_eq!(host.pumps.len(), before + 1);
    assert_eq!(host.pumps.last().unwrap().0.offset, 40);
    vm.settle(&mut host).unwrap();
    assert_eq!(host.pumps.len(), before + 1);
}

#[test]
fn a_completion_pump_error_keeps_the_handler_location() {
    let bytes = page(b"MV\x41\x7fZZ\0");
    let page = ExecutablePage::decode(&bytes).unwrap();
    let mut host = AudioHost {
        pump_error: true,
        ..AudioHost::default()
    };
    let error = Vm::new(100).unwrap().step(&page, &mut host).unwrap_err();
    assert_eq!(error.location.offset, 32);
    assert_eq!(error.kind, ErrorKind::HostUnavailable("audio messages"));
}

#[test]
fn a_deferred_menu_pump_error_keeps_the_choice_handler_location() {
    for explicit_settle in [false, true] {
        let mut body = b"$".to_vec();
        body.extend(41_u32.to_le_bytes());
        body.extend(b"\x82\xa0$]ZZ\0");
        let bytes = page(&body);
        let page = ExecutablePage::decode(&bytes).unwrap();
        let mut vm = Vm::new(100).unwrap();
        let mut host = AudioHost::default();
        while !matches!(vm.step(&page, &mut host).unwrap(), Event::Choice { .. }) {}
        vm.choose(1).unwrap();
        host.pump_error = true;
        let error = if explicit_settle {
            vm.settle(&mut host).unwrap_err()
        } else {
            vm.step(&page, &mut host).unwrap_err()
        };
        assert_eq!(error.location.offset, 40);
        assert_eq!(error.kind, ErrorKind::HostUnavailable("audio messages"));
    }
}

#[test]
fn sf_with_a_mode_above_one_keeps_the_music() {
    let mut host = AudioHost::default();
    let vm = run(b"SS\x42\x7fSF\xffZZ\0", &mut host);
    assert_eq!(vm.audio().music, 2);
    assert!(vm.audio().music_voice.is_some());
    assert_ne!(host.traces.last().unwrap().action, Action::Stop);
}

#[test]
fn sv_keeps_only_the_low_byte_of_a_volume() {
    let mut host = AudioHost::default();
    let vm = run(b"SV\x43\x7f\x01\xff\x7fZZ\0", &mut host);
    assert_eq!(vm.audio().volume, [0xffff, 0xffff]);
}

#[test]
fn a_one_sided_first_volume_set_is_not_modelled() {
    let bytes = page(b"SV\x41\x7f\x44\x7fZZ\0");
    let page = ExecutablePage::decode(&bytes).unwrap();
    let mut host = AudioHost::default();
    let error = Vm::new(100).unwrap().step(&page, &mut host).unwrap_err();
    assert!(matches!(error.kind, ErrorKind::Unimplemented(_)));
}

#[test]
fn sw_rejects_an_unsupported_rate() {
    let mut host = AudioHost::default();
    let vm = run(
        b"!\x8a\x49\x7fSW\x8a\x7f\x42\x7f\x40\x7f\x50\x7fZZ\0",
        &mut host,
    );
    assert_eq!(vm.variable(10).unwrap(), 0);
}

#[test]
fn headless_sc_reports_minutes_seconds_and_frames_of_the_physical_track() {
    let bytes = page(b"SS\x42\x7fSC\x8a\x7fZZ\0");
    let page = ExecutablePage::decode(&bytes).unwrap();
    let mut host = AudioHost {
        frames: 10_000_000,
        ..AudioHost::default()
    };
    let mut vm = Vm::new(100).unwrap();
    vm.step(&page, &mut host).unwrap();
    host.advance(61_500);
    vm.step(&page, &mut host).unwrap();
    // 61.5 s is 4612 frames at 75 Hz: 1 minute, 1 second, frame 37.
    assert_eq!(
        (10..14)
            .map(|at| vm.variable(at).unwrap())
            .collect::<Vec<_>>(),
        [2, 1, 1, 37]
    );
}

#[test]
fn a_busy_rewrite_keeps_the_replacement_start_time() {
    // Each replacing SP leaves one more queued message, so the second voice's
    // reset DONE is dispatched by a later handler, while the third voice's
    // header is still in the queue.
    let bytes = page(
        b"SP\x41\x7f\x40\x7fSP\x41\x7f\x43\x7fSP\x41\x7f\x43\x7fSU\x8a\x7f\x8b\x7fSU\x8c\x7f\x8d\x7fZZ\0",
    );
    let page = ExecutablePage::decode(&bytes).unwrap();
    let mut host = AudioHost {
        frames: 1000,
        ..AudioHost::default()
    };
    let mut vm = Vm::new(100).unwrap();
    for _ in 0..3 {
        vm.step(&page, &mut host).unwrap();
    }
    let started = vm.audio().effect_voice.unwrap().started_ms;
    host.advance(50);
    vm.step(&page, &mut host).unwrap();
    vm.step(&page, &mut host).unwrap();
    assert_eq!(vm.audio().effect_voice.unwrap().started_ms, started);
    let rewrites: Vec<_> = host
        .traces
        .iter()
        .filter(|trace| trace.action == Action::Repeat)
        .map(|trace| trace.available)
        .collect();
    assert_eq!(rewrites, [false, false]);
    assert_eq!(vm.variable(12).unwrap(), 1);
    assert!(
        vm.variable(13).unwrap() >= 50,
        "{}",
        vm.variable(13).unwrap()
    );
}

#[test]
fn st_dispatches_effect_messages_while_it_waits() {
    let mut host = AudioHost::default();
    run(b"SP\x41\x7f\x43\x7fST\x41\x7fZZ\0", &mut host);
    let fade = host
        .traces
        .iter()
        .position(|trace| trace.action == Action::Fade)
        .unwrap();
    assert!(
        host.traces[fade..]
            .iter()
            .any(|trace| trace.action == Action::Repeat && trace.source == Some(Source::Effect(1))),
        "{:?}",
        host.traces
    );
}

#[test]
fn the_first_effect_command_applies_the_native_cache_defaults() {
    // 0x413D2B allocates 500 KiB and 256 slots; SQ's 0x41431D adds a 500 KiB
    // stereo buffer. SA values set earlier are kept.
    let mut host = AudioHost::default();
    let vm = run(b"SM\x41\x7fZZ\0", &mut host);
    let audio = vm.audio();
    assert_eq!(
        (audio.cache_kib, audio.stereo_kib, audio.cache_slots),
        (500, 0, 256)
    );
    let vm = run(b"SA\0\x42\x7fSQ\x41\x7f\x41\x7f\x41\x7fZZ\0", &mut host);
    let audio = vm.audio();
    assert_eq!(
        (audio.cache_kib, audio.stereo_kib, audio.cache_slots),
        (2, 500, 256)
    );
}
