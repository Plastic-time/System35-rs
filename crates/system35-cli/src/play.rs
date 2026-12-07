use std::ffi::OsString;
use std::path::Path;
use std::thread;
use std::time::Duration;

use system35_core::ald::ArchiveSet;
use system35_core::sco::{ExecutablePage, Opcode};
use system35_core::vm::{
    ChoiceOption, DEFAULT_STEP_LIMIT, ErrorKind, Event, GraphicResult, Host, Location,
    PointerSample, TextDraw, Vm,
};
use system35_desktop::Window;
use system35_host::input::{KeyRepeat, MenuInput, MenuState, project_menu_height};
use system35_host::timing::AnimationHost;
use system35_host::{Error, Frame, Rect, Scene};

use crate::{
    Result, input,
    render::{At, Output, load_image},
    runner::TextHost,
};

fn platform(error: impl std::fmt::Display) -> Error {
    Error::Io(std::io::Error::other(error.to_string()))
}

fn copy_frame(frame: &Frame) -> std::result::Result<Frame, Error> {
    let mut indices = Vec::new();
    indices
        .try_reserve_exact(frame.indices.len())
        .map_err(|_| Error::Allocation)?;
    indices.extend_from_slice(&frame.indices);
    Ok(Frame {
        width: frame.width,
        height: frame.height,
        indices,
        palette: frame.palette,
    })
}

struct Clock {
    started: u32,
    baseline: u32,
}

#[derive(Clone, Copy)]
struct AudioTime {
    tick: u32,
    milliseconds: u64,
}

impl AudioTime {
    fn now(self, clock: &Clock) -> u64 {
        self.milliseconds
            .saturating_add(u64::from(clock.ticks().wrapping_sub(self.tick)))
    }
}

fn pump_audio(audio: &mut Option<crate::audio::Assets>, milliseconds: u64) {
    if let Some(audio) = audio {
        audio.pump(milliseconds);
    }
}

impl Clock {
    fn ticks(&self) -> u32 {
        self.baseline
            .wrapping_add(system35_desktop::ticks().wrapping_sub(self.started))
    }
}

struct Input<'a> {
    window: &'a mut Window,
    clock: &'a Clock,
    audio: &'a mut Option<crate::audio::Assets>,
    audio_time: AudioTime,
}
impl system35_host::live::Window for Input<'_> {
    fn skip(&self) -> bool {
        self.window.skip()
    }
    fn clear_skip(&mut self) {
        self.window.set_skip(false);
    }
    fn ticks(&self) -> u32 {
        self.clock.ticks()
    }
    fn pump(&mut self) -> std::result::Result<system35_host::live::Pump, Error> {
        self.window.pump().map_err(platform)
    }
    fn active(&self) -> bool {
        self.window.active()
    }
    fn audio_pump(&mut self) -> std::result::Result<(), Error> {
        pump_audio(self.audio, self.audio_time.now(self.clock));
        Ok(())
    }
    fn key(&self, mode: u16) -> u16 {
        self.window.key(mode)
    }
    fn idle(&mut self) {
        thread::sleep(Duration::from_millis(1));
    }
}
impl system35_host::live::MenuWindow for Input<'_> {
    fn cursor_steps(&self) -> Option<u16> {
        self.window.cursor_steps()
    }
    fn client_to_screen(&self, point: (i32, i32)) -> std::result::Result<(i32, i32), Error> {
        self.window.client_to_screen(point).map_err(platform)
    }
    fn cursor_position(&self) -> Option<(i32, i32)> {
        self.window.cursor_position().ok()
    }
    fn set_cursor_position(&mut self, point: (i32, i32)) -> std::result::Result<(), Error> {
        self.window
            .set_cursor_position(point)
            .map(drop)
            .map_err(platform)
    }
    fn menu_pointer(&self) -> [u16; 3] {
        self.window.menu_client_pointer()
    }
}
fn poll_key(
    window: &mut Window,
    clock: &Clock,
    state: &mut KeyRepeat,
    repeat: bool,
    audio: &mut Option<crate::audio::Assets>,
    audio_time: AudioTime,
) -> std::result::Result<u16, Error> {
    system35_host::live::poll_key(
        &mut Input {
            window,
            clock,
            audio,
            audio_time,
        },
        state,
        repeat,
    )
}

/// All presentation and waits stay on the thread which owns the HWND.
struct Driver<'a> {
    window: &'a mut Window,
    clock: &'a Clock,
    shown: &'a mut Option<Frame>,
    keys: &'a mut KeyRepeat,
    audio: &'a mut Option<crate::audio::Assets>,
    audio_time: AudioTime,
}

impl Driver<'_> {
    fn until(&mut self, deadline: u32, interrupt: bool) -> std::result::Result<u16, Error> {
        system35_host::live::until(
            &mut Input {
                window: self.window,
                clock: self.clock,
                audio: self.audio,
                audio_time: self.audio_time,
            },
            self.keys,
            deadline,
            interrupt,
        )
    }
}

impl AnimationHost for Driver<'_> {
    fn capture_source(
        &mut self,
        surface: &system35_host::Surface,
        palette: &system35_host::Palette,
        viewport: Rect,
    ) -> std::result::Result<(), Error> {
        self.window.set_capture_source(Frame {
            width: viewport.width,
            height: viewport.height,
            indices: surface.region(viewport)?,
            palette: *palette,
        });
        Ok(())
    }
    fn ticks(&self) -> u32 {
        self.clock.ticks()
    }
    fn input(&mut self) -> std::result::Result<u16, Error> {
        poll_key(
            self.window,
            self.clock,
            self.keys,
            false,
            self.audio,
            self.audio_time,
        )
    }
    fn present(&mut self, frame: &Frame) -> std::result::Result<(), Error> {
        self.window.present(frame).map_err(platform)?;
        *self.shown = Some(copy_frame(frame)?);
        Ok(())
    }
    fn present_regions(
        &mut self,
        surface: &system35_host::Surface,
        palette: &system35_host::Palette,
        viewport: Rect,
        regions: &[Rect],
    ) -> std::result::Result<(), Error> {
        system35_host::live::update_shown(self.shown, surface, palette, viewport, regions)?;
        self.window
            .present_surface_regions(surface, palette, viewport, regions)
            .map_err(platform)
    }
    fn wait_until(&mut self, deadline: u32) -> std::result::Result<(), Error> {
        self.until(deadline, false).map(|_| ())
    }
    fn wait_until_or_input(&mut self, deadline: u32) -> std::result::Result<u16, Error> {
        self.until(deadline, true)
    }
}

struct PlayHost {
    environment: TextHost,
    /// Scenario ALD links and their SCO sizes, for LD to check its PCs.
    pages: Vec<(u32, u32)>,
    window: Window,
    clock: Clock,
    audio_time: AudioTime,
    scene: Scene,
    images: ArchiveSet<crate::files::GameFile>,
    shown: Option<Frame>,
    failure: Option<Error>,
    break_wait: bool,
    title: bool,
    title_reached: bool,
    menu: Option<MenuInput>,
    menu_state: MenuState,
    highlighted: Option<usize>,
    trace: bool,
    location: Location,
    keys: KeyRepeat,
    last_pointer: Option<Location>,
    marker: [u8; 32],
    saves: crate::saves::Saves,
    capture_dirty: bool,
}

impl PlayHost {
    fn pointer_trace(&mut self, location: Location) {
        if self.trace && self.last_pointer != Some(location) {
            eprintln!(
                "checkpoint pointer {} 0x{:x}",
                location.page, location.offset
            );
        }
        self.last_pointer = Some(location);
    }
    fn effect<T>(
        &mut self,
        result: std::result::Result<T, Error>,
    ) -> std::result::Result<T, ErrorKind> {
        result.map_err(|error| {
            self.failure = Some(error);
            ErrorKind::HostUnavailable("desktop")
        })
    }

    fn pump(&mut self) -> std::result::Result<bool, ErrorKind> {
        if self.capture_dirty {
            let source = self.scene.capture_frame();
            let source = self.effect(source)?;
            self.window.set_capture_source(source);
            self.capture_dirty = false;
        }

        let result = self
            .window
            .pump()
            .map(|events| events.open)
            .map_err(platform);
        let open = self.effect(result)?;
        if let Some(face) = self.window.take_font() {
            let result = self.scene.select_saved_font(&face);
            if let Some(error) = self.effect(result)? {
                self.window
                    .persistence_notice(&format!("font {face} is unavailable: {error}"));
            }
        }
        Ok(open)
    }

    fn present(&mut self) -> std::result::Result<(), ErrorKind> {
        self.capture_dirty = false;
        self.window.set_frozen(self.scene.frozen());
        if self.scene.frozen() {
            let source = self.scene.capture_frame();
            let source = self.effect(source)?;
            self.window.set_capture_source(source);
            let viewport = self.scene.viewport();
            let result = self
                .window
                .set_viewport_size((viewport.width, viewport.height))
                .map_err(platform);
            return self.effect(result);
        }
        let frame = self.scene.frame();
        let frame = self.effect(frame)?;
        let result = Driver {
            window: &mut self.window,
            clock: &self.clock,
            audio: &mut self.environment.audio,
            audio_time: self.audio_time,
            shown: &mut self.shown,
            keys: &mut self.keys,
        }
        .present(&frame);
        self.effect(result)
    }

    fn choose(&mut self) -> std::result::Result<Option<usize>, ErrorKind> {
        if !self.pump()? {
            return Err(ErrorKind::HostUnavailable("window closed"));
        }
        let (rect, row) = self.scene.menu_geometry();
        if row > 0 {
            pump_audio(
                &mut self.environment.audio,
                self.audio_time.now(&self.clock),
            );
        }
        let viewport = self.scene.viewport();
        let count = self
            .menu
            .as_ref()
            .ok_or(ErrorKind::Bounds("desktop menu"))?
            .count();
        let result = project_menu_height(
            rect,
            row,
            count,
            self.window.client_size(),
            (viewport.width, viewport.height),
            self.scene.fixed_menu_height(),
        );
        let (rect, row) = self.effect(result)?;
        let result = self
            .menu
            .as_mut()
            .ok_or(ErrorKind::Bounds("desktop menu"))?
            .geometry(rect, row);
        self.effect(result)?;
        let menu = self
            .menu
            .as_mut()
            .ok_or(ErrorKind::Bounds("desktop menu"))?;
        let update = system35_host::live::poll_menu(
            &Input {
                window: &mut self.window,
                clock: &self.clock,
                audio: &mut self.environment.audio,
                audio_time: self.audio_time,
            },
            menu,
        );
        self.menu_state = self.menu.as_ref().unwrap().state();
        if update.highlight != self.highlighted {
            let result = self.scene.set_highlight(self.highlighted, update.highlight);
            self.effect(result)?;
            self.highlighted = update.highlight;
            self.present()?;
        }
        Ok(update.answer)
    }
}

impl Host for PlayHost {
    fn request_quit(&mut self) -> std::result::Result<bool, ErrorKind> {
        let result = self.window.request_close().map_err(platform);
        self.effect(result)
    }
    fn save_store(&mut self) -> Option<&mut dyn system35_core::vm::save::Store> {
        Some(&mut self.saves)
    }
    fn save_notice(&mut self, message: &str) {
        self.window
            .persistence_notice(&format!("save operation failed: {message}"));
    }
    fn scenario_location(&mut self, location: Location) -> bool {
        self.pages
            .iter()
            .any(|&(page, size)| page == location.page && location.offset < size)
    }
    fn restore_graphics(
        &mut self,
        bytes: &[u8; system35_core::asd::GRAPHICS_BYTES],
    ) -> std::result::Result<(), ErrorKind> {
        self.scene
            .restore_save(bytes)
            .map_err(|_| ErrorKind::Save(system35_core::asd::Error::Bounds("font size")))
    }
    fn audio_pump(&mut self, _: Location, milliseconds: u64) -> std::result::Result<(), ErrorKind> {
        self.audio_time = AudioTime {
            tick: self.clock.ticks(),
            milliseconds,
        };
        pump_audio(&mut self.environment.audio, milliseconds);
        Ok(())
    }
    fn audio_prepare(
        &mut self,
        trace: &system35_core::vm::audio::Trace,
    ) -> std::result::Result<(), ErrorKind> {
        if let Some(audio) = &mut self.environment.audio {
            audio.prepare(trace);
        }
        Ok(())
    }
    fn audio_status(
        &mut self,
    ) -> std::result::Result<Option<system35_core::vm::audio::LiveStatus>, ErrorKind> {
        use system35_core::vm::audio::{LiveStatus, MusicStatus, Source};
        let Some(audio) = &mut self.environment.audio else {
            return Ok(None);
        };
        Ok(Some(audio.status().map_or_else(
            LiveStatus::default,
            |snapshot| LiveStatus {
                music: snapshot.music.and_then(|voice| {
                    match voice.source {
                        Source::Cd(physical_track) => Some(MusicStatus {
                            physical_track,
                            position_75hz: ((u128::from(voice.position_frames) * 75)
                                / u128::from(voice.sample_rate.max(1)))
                            .min(u128::from(u64::MAX))
                                as u64,
                            remaining_repeats: voice.remaining_repeats,
                        }),
                        _ => None,
                    }
                }),
                effect_elapsed_ms: snapshot.effect.map(|voice| voice.elapsed_ms()),
            },
        )))
    }
    fn audio_wait(&mut self, milliseconds: u32) -> std::result::Result<(), ErrorKind> {
        let started = self.clock.ticks();
        while self.clock.ticks().wrapping_sub(started) < milliseconds {
            pump_audio(
                &mut self.environment.audio,
                self.audio_time.now(&self.clock),
            );
            let result = self.window.pump().map_err(platform).and_then(|pump| {
                if pump.open {
                    Ok(())
                } else {
                    Err(Error::Unsupported("window closed"))
                }
            });
            self.effect(result)?;
            thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    }
    fn audio_source(
        &mut self,
        source: system35_core::vm::audio::Source,
    ) -> std::result::Result<Option<system35_core::vm::audio::SourceInfo>, ErrorKind> {
        self.environment.audio_source(source)
    }
    fn audio_trace(&mut self, trace: &system35_core::vm::audio::Trace) {
        self.environment.audio_trace(trace);
    }
    fn command(&mut self, _: Opcode, _: &[u16], _: Option<&[u8]>) {}
    fn graphics(
        &mut self,
        op: Opcode,
        values: &[u16],
        text: Option<&[u8]>,
    ) -> std::result::Result<GraphicResult, ErrorKind> {
        if op.bytes() == b"A" {
            if !self.window.skip() {
                self.scene.wait_marker(&self.marker);
                self.present()?;
                loop {
                    let result = poll_key(
                        &mut self.window,
                        &self.clock,
                        &mut self.keys,
                        true,
                        &mut self.environment.audio,
                        self.audio_time,
                    );
                    if self.effect(result)? != 0 || self.window.skip() {
                        break;
                    }
                    thread::sleep(Duration::from_millis(1));
                }
            }
            let result = self.scene.clear_message(true);
            self.effect(result)?;
            self.present()?;
            return Ok(GraphicResult::Done);
        }
        if op.bytes() == b"MT" {
            let result = self
                .window
                .set_title_bytes(text.unwrap_or_default())
                .map_err(platform);
            self.effect(result)?;
            return Ok(GraphicResult::Done);
        }
        if matches!(op.bytes(), [b'P', b'F' | b'W', 0..=3] | b"CE") {
            if self.trace {
                eprintln!(
                    "effect start {} 0x{:x} {op} {:?} ticks={}",
                    self.location.page,
                    self.location.offset,
                    values,
                    self.clock.ticks()
                );
            }
            let mut driver = Driver {
                window: &mut self.window,
                clock: &self.clock,
                audio: &mut self.environment.audio,
                audio_time: self.audio_time,
                shown: &mut self.shown,
                keys: &mut self.keys,
            };
            let result = self.scene.animate(op, values, &mut driver);
            crate::render::report_unavailable_effect(&mut self.scene);
            self.window.set_frozen(self.scene.frozen());
            if self.trace {
                eprintln!(
                    "effect end {} 0x{:x} {op} ticks={}",
                    self.location.page,
                    self.location.offset,
                    self.clock.ticks()
                );
            }
            return self.effect(result);
        }
        let images = &mut self.images;
        let result = self.scene.command(op, values, |id| load_image(images, id));
        crate::render::report_unavailable_effect(&mut self.scene);
        let result = self.effect(result)?;
        self.capture_dirty = true;
        if matches!(
            op.bytes(),
            [b'G', 0..=1] | b"CF" | b"CB" | b"CC" | b"CS" | b"EC" | b"WV" | [b'B', 4] | b"Y" | b"A"
        ) {
            self.present()?;
        }
        Ok(result)
    }
    fn text(&mut self, draw: &TextDraw) -> std::result::Result<(), ErrorKind> {
        let result = self.scene.text(draw);
        self.effect(result)?;
        self.present()
    }
    fn menu(&mut self, options: &[ChoiceOption]) -> std::result::Result<(), ErrorKind> {
        self.window.set_skip(false);
        let result = self.scene.menu(options);
        self.capture_dirty = true;
        self.effect(result)?;
        let (rect, row) = self.scene.menu_geometry();
        let viewport = self.scene.viewport();
        let result = project_menu_height(
            rect,
            row,
            options.len(),
            self.window.client_size(),
            (viewport.width, viewport.height),
            self.scene.fixed_menu_height(),
        );
        let (rect, row) = self.effect(result)?;
        let result = MenuInput::with_state(
            rect,
            row,
            options.len(),
            self.window.menu_client_pointer(),
            self.menu_state,
        );
        let mut menu = self.effect(result)?;
        let result = system35_host::live::enter_menu(
            &mut Input {
                window: &mut self.window,
                clock: &self.clock,
                audio: &mut self.environment.audio,
                audio_time: self.audio_time,
            },
            &mut menu,
        );
        self.effect(result)?;
        self.menu = Some(menu);
        self.highlighted = None;
        self.choose()?;
        self.present()
    }
    fn menu_closed(&mut self) -> std::result::Result<(), ErrorKind> {
        self.menu = None;
        self.highlighted = None;
        let result = self.scene.menu_closed();
        self.effect(result)?;
        self.present()
    }
    fn text_cleared(&mut self) -> std::result::Result<(), ErrorKind> {
        let result = self.scene.clear_message(true);
        self.effect(result)?;
        self.present()
    }
    fn ticks(&self) -> u32 {
        self.clock.ticks()
    }
    fn advance(&mut self, _: u32) {}
    fn wait(&mut self, frames: u16) -> std::result::Result<u16, ErrorKind> {
        if matches!(frames, 10000 | 10001) {
            self.break_wait = frames == 10001;
            return Ok(0);
        }
        if self.trace {
            eprintln!(
                "wait start {} 0x{:x} Y3 {frames} ticks={}",
                self.location.page,
                self.location.offset,
                self.clock.ticks()
            );
        }
        let result = system35_host::live::y3(
            &mut Input {
                window: &mut self.window,
                clock: &self.clock,
                audio: &mut self.environment.audio,
                audio_time: self.audio_time,
            },
            frames,
            self.break_wait,
        );
        let input = self.effect(result)?;
        if self.trace {
            eprintln!(
                "wait end {} 0x{:x} Y3 {input} ticks={}",
                self.location.page,
                self.location.offset,
                self.clock.ticks()
            );
        }
        Ok(input)
    }
    fn random(&mut self, upper: u16) -> u16 {
        self.environment.random(upper)
    }
    fn timer(&mut self, location: Location, elapsed: u16) -> u16 {
        self.environment.timer(location, elapsed)
    }
    fn desktop(&mut self) -> std::result::Result<[u16; 3], ErrorKind> {
        Ok(self.window.desktop())
    }
    fn pointer(&mut self, location: Location) -> std::result::Result<[u16; 3], ErrorKind> {
        self.pointer_trace(location);
        if self.title {
            self.title_reached = true;
        }
        if !self.pump()? {
            return Err(ErrorKind::HostUnavailable("window closed"));
        }
        Ok(self
            .environment
            .pointer_override(location)
            .unwrap_or_else(|| self.window.pointer()))
    }
    fn pointer_sample(
        &mut self,
        location: Location,
    ) -> std::result::Result<PointerSample, ErrorKind> {
        self.pointer_trace(location);
        if self.title {
            self.title_reached = true;
        }
        if !self.pump()? {
            return Err(ErrorKind::HostUnavailable("window closed"));
        }
        if self.environment.pointer_override(location).is_none() {
            thread::sleep(Duration::from_millis(1));
        }
        Ok(
            if let Some(point) = self.environment.pointer_override(location) {
                PointerSample::Position(point)
            } else if !self.window.active() {
                PointerSample::Inactive
            } else {
                self.window
                    .pointer_sample()
                    .map_or(PointerSample::Unchanged, PointerSample::Position)
            },
        )
    }
    fn key(&mut self, mode: u16) -> std::result::Result<u16, ErrorKind> {
        if matches!(mode, 1..=3) {
            self.window.set_skip(false);
        }
        if mode >= 2 {
            if !self.pump()? {
                return Err(ErrorKind::HostUnavailable("window closed"));
            }
            return Ok(self.window.key(mode));
        }
        if self.trace {
            eprintln!(
                "key wait {} 0x{:x} {mode}",
                self.location.page, self.location.offset
            );
        }
        let result = system35_host::live::wait_key(
            &mut Input {
                window: &mut self.window,
                clock: &self.clock,
                audio: &mut self.environment.audio,
                audio_time: self.audio_time,
            },
            &mut self.keys,
            mode,
        );
        self.effect(result)
    }
    fn live_input(&self) -> bool {
        true
    }
}

pub fn run(args: &[OsString]) -> Result<u8> {
    let (directory, args) = args.split_first().ok_or(crate::USAGE)?;
    let (mut seed, mut baseline, mut font, mut input_file, mut at, mut out, mut runtime, mut music) =
        (None, None, None, None, None, None, None, None);
    let mut save_dir = None;
    let mut limit = DEFAULT_STEP_LIMIT;
    let mut seen = std::collections::BTreeSet::new();
    let mut trace = false;
    let mut args = args.iter();
    while let Some(option) = args.next() {
        if !seen.insert(option) {
            return Err(format!("repeated {}", option.to_string_lossy()).into());
        }
        if option == "--trace" {
            trace = true;
            continue;
        }
        let value = args.next().ok_or("play option requires a value")?;
        let string = || value.to_str().ok_or("play option requires Unicode text");
        match option.to_str() {
            Some("--seed") => {
                seed = Some(
                    string()?
                        .parse::<u32>()
                        .map_err(|_| "--seed must be a u32 integer")?,
                )
            }
            Some("--clock-baseline") => {
                baseline = Some(
                    string()?
                        .parse::<u32>()
                        .map_err(|_| "--clock-baseline must be a u32 integer")?,
                )
            }
            Some("--font") => font = Some(string()?),
            Some("--input") => input_file = Some(value),
            Some("--runtime") => runtime = Some(value),
            Some("--music") => music = Some(value),
            Some("--save-dir") => save_dir = Some(value),
            Some("--step-limit") => {
                limit = string()?
                    .parse()
                    .map_err(|_| "--step-limit must be positive")?;
                if limit == 0 {
                    return Err("--step-limit must be positive".into());
                }
            }
            Some("--at") => at = Some(At::parse(string()?)?),
            Some("--out") => out = Some(value),
            _ => return Err(format!("unknown play option {}", option.to_string_lossy()).into()),
        }
    }
    if at.is_some() != out.is_some() {
        return Err("play --at and --out must be used together".into());
    }
    if let Some(out) = out
        && !Path::new(out)
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
    {
        return Err("--out requires a .png filename".into());
    }
    // Only a testing build honors an isolated test desktop and captures audio.
    // Any other build started by a test would use the real desktop and device.
    #[cfg(not(feature = "testing"))]
    if std::env::var_os("SYSTEM35_TEST_DESKTOP").is_some() {
        return Err("SYSTEM35_TEST_DESKTOP requires a testing build; this build would use the real desktop and sound device".into());
    }
    let output = out.map(|out| Output::create(Path::new(out))).transpose()?;
    let mut output = output;
    let files = crate::files::GameFiles::open(Path::new(directory))?;
    let saves = crate::saves::Saves::new(&files, save_dir.map(Path::new))?;
    let _notice_log = system35_desktop::NoticeLog::open(saves.directory());

    let mut scenarios = input::game_set(&files, b'S')?;
    let images = input::game_set(&files, b'G')?;
    let mut vm = Vm::new(limit)?;
    let assets = files.runtime_assets(runtime.map(Path::new))?;
    let marker = assets.marker;
    let (settings, settings_error) =
        match system35_host::settings::Settings::read(saves.directory()) {
            Ok(settings) => (settings, None),
            Err(error) => (system35_host::settings::Settings::default(), Some(error)),
        };
    let selected_font = settings.font_name.clone();
    let window =
        Window::with_ui(assets.ui, settings, saves.directory().to_path_buf()).map_err(platform)?;
    if let Some(error) = settings_error {
        window.keep_settings_file();
        window.persistence_notice(&format!(
            "cannot read settings: {error}; defaults are used and the file is kept"
        ));
    }
    let started = system35_desktop::ticks();
    let baseline = baseline.unwrap_or(started);
    let seed = seed.unwrap_or(baseline);
    let clock = Clock { started, baseline };
    let mut environment = TextHost::new(seed, baseline);
    let mut audio = crate::audio::Assets::open(&files, music.map(Path::new), trace)?;
    #[cfg(feature = "testing")]
    let sink: std::io::Result<Box<dyn system35_host::audio_runtime::OutputSink>> =
        crate::audio::capture::Sink::new(
            std::env::var_os("SYSTEM35_AUDIO_CAPTURE").map(std::path::PathBuf::from),
        )
        .map(|sink| Box::new(sink) as Box<dyn system35_host::audio_runtime::OutputSink>);
    #[cfg(not(feature = "testing"))]
    let sink: std::io::Result<Box<dyn system35_host::audio_runtime::OutputSink>> =
        system35_desktop::audio::WaveOut::open()
            .map(|sink| Box::new(sink) as Box<dyn system35_host::audio_runtime::OutputSink>);
    match sink.and_then(|sink| audio.start(sink)) {
        Ok(()) => {}
        Err(error) => eprintln!("notice: audio output unavailable: {error}"),
    }
    environment.audio = Some(audio);
    if let Some(file) = input_file {
        environment.load_input(file)?;
    }
    let mut scene = Scene::new()?;
    // An explicit --font must exist; a saved face may be gone on this machine.
    match font {
        Some(face) => scene.set_font(face)?,
        None => {
            if let Some(error) = scene.select_saved_font(&selected_font)? {
                window.persistence_notice(&format!(
                    "font {selected_font} is unavailable: {error}"
                ));
            }
        }
    }
    window.set_capture_source(scene.capture_frame()?);
    let audio_time = AudioTime {
        tick: clock.ticks(),
        milliseconds: 0,
    };
    let pages = scenarios
        .entries()
        .filter_map(|entry| Some((u32::try_from(entry.link.index).ok()?, entry.size)))
        .collect();
    let mut host = PlayHost {
        environment,
        pages,
        window,
        clock,
        audio_time,
        scene,
        images,
        shown: None,
        failure: None,
        break_wait: true,
        title: at == Some(At::Title),
        title_reached: false,
        menu: None,
        menu_state: MenuState::default(),
        highlighted: None,
        trace,
        location: Location { page: 0, offset: 0 },
        keys: KeyRepeat::default(),
        last_pointer: None,
        marker,
        saves,
        capture_dirty: false,
    };
    let mut visits = 0;
    let mut checkpoint = false;
    let mut check_pc = true;
    loop {
        let link = vm.page() as usize;
        let index = scenarios
            .entries()
            .position(|entry| entry.link.index == link)
            .ok_or("missing scenario ALD link")?;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(usize::try_from(
            scenarios.entry(index).ok_or("missing scenario entry")?.size,
        )?)?;
        scenarios.write_entry(index, &mut bytes)?;
        let page = ExecutablePage::decode(&bytes)?;
        while vm.page() == page.header.page_id {
            if !host.pump().map_err(|error| format!("{error:?}"))? {
                return Ok(0);
            }
            vm.settle(&mut host)?;
            host.location = Location {
                page: vm.page(),
                offset: vm.offset().unwrap_or(page.header.header_size),
            };
            if check_pc
                && let Some(At::Pc { location, visit }) = &at
                && vm.offset().unwrap_or(page.header.header_size) == location.offset
                && vm.page() == location.page
            {
                visits += 1;
                checkpoint = visits == *visit;
            }
            let event = if checkpoint {
                None
            } else {
                match vm.step(&page, &mut host) {
                    Ok(event) => Some(event),
                    Err(error) => {
                        if let Some(Error::Io(io)) = &host.failure
                            && io.kind() == std::io::ErrorKind::Interrupted
                        {
                            return Ok(0);
                        }
                        if error.kind == ErrorKind::HostUnavailable("window closed") {
                            return Ok(0);
                        }
                        if let Some(failure) = host.failure.take() {
                            return Err(format!("{error}: {failure}").into());
                        }
                        return Err(error.into());
                    }
                }
            };
            check_pc = vm.last_instruction().is_some();
            checkpoint |= host.title_reached
                || match (&at, &event) {
                    (Some(At::Message(n)), Some(Event::Message { .. })) => {
                        vm.coverage().messages as usize == *n
                    }
                    (Some(At::Choice(n)), Some(Event::Choice { .. })) => {
                        vm.coverage().choices as usize == *n
                    }
                    _ => false,
                };
            if trace {
                let point = match &event {
                    Some(Event::Message { .. }) => Some(("message", vm.coverage().messages)),
                    Some(Event::Choice { .. }) => Some(("choice", vm.coverage().choices)),
                    _ if host.title_reached => Some(("title", 1)),
                    _ => None,
                };
                if let Some((kind, count)) = point {
                    eprintln!(
                        "checkpoint {kind} {count} {} 0x{:x}",
                        vm.page(),
                        vm.offset().unwrap_or(0)
                    );
                }
            }
            if checkpoint {
                let frame = host
                    .shown
                    .as_ref()
                    .ok_or("checkpoint has no presented frame")?;
                output
                    .take()
                    .ok_or("checkpoint output unavailable")?
                    .finish(frame)?;
                eprintln!(
                    "checkpoint: seed={seed} clock-baseline={baseline} instructions={} messages={} choices={}",
                    vm.coverage().instructions,
                    vm.coverage().messages,
                    vm.coverage().choices
                );
                while host.pump().map_err(|error| format!("{error:?}"))? {
                    thread::sleep(Duration::from_millis(10));
                }
                return Ok(0);
            }
            match event {
                Some(Event::Halt) => {
                    return if at.is_some() {
                        Err("scenario halted before play checkpoint".into())
                    } else {
                        Ok(0)
                    };
                }
                Some(Event::Choice { .. }) => {
                    let answer = loop {
                        match host.choose() {
                            Ok(Some(answer)) => break answer,
                            Ok(None) => {}
                            Err(ErrorKind::HostUnavailable("window closed")) => return Ok(0),
                            Err(error) => return Err(format!("{error:?}").into()),
                        }
                        thread::sleep(Duration::from_millis(1));
                    };
                    vm.choose(answer)?;
                }
                _ => {}
            }
        }
    }
}
