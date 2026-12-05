use std::ffi::OsString;
use std::fs::File;
use std::io::Read;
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
use system35_host::input::{KeyRepeat, MenuInput, project_menu};
use system35_host::timing::{self, AnimationHost};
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

impl Clock {
    fn ticks(&self) -> u32 {
        self.baseline
            .wrapping_add(system35_desktop::ticks().wrapping_sub(self.started))
    }
}

fn poll_key(
    window: &mut Window,
    clock: &Clock,
    state: &mut KeyRepeat,
    repeat: bool,
) -> std::result::Result<u16, Error> {
    let pump = |window: &mut Window| {
        if window.pump().map_err(platform)? {
            Ok(())
        } else {
            Err(Error::Io(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "window closed",
            )))
        }
    };
    if let Some(deadline) = state.before_poll(repeat, clock.ticks()) {
        while clock.ticks() < deadline {
            pump(window)?;
            thread::sleep(Duration::from_millis(1));
        }
    }
    pump(window)?;
    let mut mask = window.key(1);
    if mask == 16 {
        loop {
            pump(window)?;
            let pressed = window.key(6) & 48;
            if pressed == 48 {
                mask = 48;
                break;
            }
            if pressed != 16 {
                break;
            }
            thread::sleep(Duration::from_millis(1));
        }
    }
    if !window.active() {
        mask = 0;
    }
    state.sampled(mask);
    Ok(mask)
}

/// All presentation and waits stay on the thread which owns the HWND.
struct Driver<'a> {
    window: &'a mut Window,
    clock: &'a Clock,
    shown: &'a mut Option<Frame>,
    viewport: Rect,
    keys: &'a mut KeyRepeat,
}

impl Driver<'_> {
    fn pump(&mut self) -> std::result::Result<(), Error> {
        if self.window.pump().map_err(platform)? {
            Ok(())
        } else {
            Err(Error::Io(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "window closed",
            )))
        }
    }

    fn until(&mut self, deadline: u32, interrupt: bool) -> std::result::Result<u16, Error> {
        // The original compares absolute unsigned GetTickCount deadlines.
        // Keep its early completion when the deadline wraps.
        if interrupt {
            let input = self.input()?;
            if input != 0 {
                return Ok(input);
            }
        }
        while self.ticks() < deadline {
            self.pump()?;
            if interrupt {
                let input = self.input()?;
                if input != 0 {
                    return Ok(input);
                }
            }
            thread::sleep(Duration::from_millis(1));
        }
        Ok(0)
    }
}

impl AnimationHost for Driver<'_> {
    fn ticks(&self) -> u32 {
        self.clock.ticks()
    }
    fn input(&mut self) -> std::result::Result<u16, Error> {
        poll_key(self.window, self.clock, self.keys, false)
    }
    fn present(&mut self, frame: &Frame) -> std::result::Result<(), Error> {
        self.window.present(frame).map_err(platform)?;
        *self.shown = Some(copy_frame(frame)?);
        Ok(())
    }
    fn present_region(&mut self, frame: &Frame, dirty: Rect) -> std::result::Result<(), Error> {
        let Some(shown) = self
            .shown
            .as_mut()
            .filter(|shown| shown.width == frame.width && shown.height == frame.height)
        else {
            return self.present(frame);
        };
        let left = (i64::from(dirty.x) - i64::from(self.viewport.x))
            .clamp(0, i64::from(frame.width)) as usize;
        let top = (i64::from(dirty.y) - i64::from(self.viewport.y))
            .clamp(0, i64::from(frame.height)) as usize;
        let right = (i64::from(dirty.x) + i64::from(dirty.width) - i64::from(self.viewport.x))
            .clamp(0, i64::from(frame.width)) as usize;
        let bottom = (i64::from(dirty.y) + i64::from(dirty.height) - i64::from(self.viewport.y))
            .clamp(0, i64::from(frame.height)) as usize;
        for y in top..bottom {
            let row = y * frame.width as usize;
            shown.indices[row + left..row + right]
                .copy_from_slice(&frame.indices[row + left..row + right]);
        }
        shown.palette = frame.palette;
        self.window.present(shown).map_err(platform)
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
    window: Window,
    clock: Clock,
    scene: Scene,
    images: ArchiveSet<File>,
    shown: Option<Frame>,
    failure: Option<Error>,
    break_wait: bool,
    title: bool,
    title_reached: bool,
    menu: Option<MenuInput>,
    highlighted: Option<usize>,
    trace: bool,
    location: Location,
    keys: KeyRepeat,
    last_pointer: Option<Location>,
    marker: Option<[u8; 32]>,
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
        let result = self.window.pump().map_err(platform);
        self.effect(result)
    }

    fn present(&mut self) -> std::result::Result<(), ErrorKind> {
        if self.scene.frozen() {
            return Ok(());
        }
        let frame = self.scene.frame();
        let frame = self.effect(frame)?;
        let result = Driver {
            window: &mut self.window,
            clock: &self.clock,
            shown: &mut self.shown,
            viewport: self.scene.viewport(),
            keys: &mut self.keys,
        }
        .present(&frame);
        self.effect(result)
    }

    fn choose(&mut self) -> std::result::Result<Option<usize>, ErrorKind> {
        if !self.pump()? {
            return Err(ErrorKind::HostUnavailable("window closed"));
        }
        if !self.window.active() {
            return Ok(None);
        }
        let (rect, row) = self.scene.menu_geometry();
        let viewport = self.scene.viewport();
        let count = self
            .menu
            .as_ref()
            .ok_or(ErrorKind::Bounds("desktop menu"))?
            .count();
        let result = project_menu(
            rect,
            row,
            count,
            self.window.client_size(),
            (viewport.width, viewport.height),
        );
        let (rect, row) = self.effect(result)?;
        let result = self
            .menu
            .as_mut()
            .ok_or(ErrorKind::Bounds("desktop menu"))?
            .geometry(rect, row);
        self.effect(result)?;
        let pointer = self.window.menu_client_pointer();
        let keys = self.window.key(3);
        let update = self
            .menu
            .as_mut()
            .ok_or(ErrorKind::Bounds("desktop menu"))?
            .poll(self.clock.ticks(), pointer, keys);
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
    fn command(&mut self, _: Opcode, _: &[u16], _: Option<&[u8]>) {}
    fn graphics(
        &mut self,
        op: Opcode,
        values: &[u16],
        text: Option<&[u8]>,
    ) -> std::result::Result<GraphicResult, ErrorKind> {
        if op.bytes() == b"A" {
            let Some(marker) = self.marker else {
                return self.effect(Err(Error::Unsupported(
                    "A wait marker needs --runtime <SYSTEM35.EXE>",
                )));
            };
            self.scene.wait_marker(&marker);
            self.present()?;
            loop {
                let result = poll_key(&mut self.window, &self.clock, &mut self.keys, true);
                if self.effect(result)? != 0 {
                    break;
                }
                thread::sleep(Duration::from_millis(1));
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
                shown: &mut self.shown,
                viewport: self.scene.viewport(),
                keys: &mut self.keys,
            };
            let result = self.scene.animate(op, values, &mut driver);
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
        let result = self.effect(result)?;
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
        let result = self.scene.menu(options);
        self.effect(result)?;
        let (rect, row) = self.scene.menu_geometry();
        let viewport = self.scene.viewport();
        let result = project_menu(
            rect,
            row,
            options.len(),
            self.window.client_size(),
            (viewport.width, viewport.height),
        );
        let (rect, row) = self.effect(result)?;
        let result = MenuInput::new(rect, row, options.len(), self.window.menu_client_pointer());
        self.menu = Some(self.effect(result)?);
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
        let deadline = self.clock.ticks().wrapping_add(timing::wait_ms(frames));
        if self.trace {
            eprintln!(
                "wait start {} 0x{:x} Y3 {frames} ticks={}",
                self.location.page,
                self.location.offset,
                self.clock.ticks()
            );
        }
        let mut input = 0;
        while self.clock.ticks() < deadline {
            if !self.pump()? {
                return Err(ErrorKind::HostUnavailable("window closed"));
            }
            let keys = self.window.key(3);
            // Y3 samples captured buttons even when the pointer left the client.
            let mouse = self.window.key(2);
            input |= (keys | mouse) & 48;
            if self.break_wait && input != 0 {
                break;
            }
            thread::sleep(Duration::from_millis(1));
        }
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
        loop {
            let result = poll_key(&mut self.window, &self.clock, &mut self.keys, mode == 0);
            let keys = self.effect(result)?;
            if keys != 0 {
                return Ok(keys);
            }
            thread::sleep(Duration::from_millis(1));
        }
    }
    fn live_input(&self) -> bool {
        true
    }
}

pub fn run(args: &[OsString]) -> Result<u8> {
    let (directory, args) = args.split_first().ok_or(crate::USAGE)?;
    let (mut seed, mut baseline, mut font, mut input_file, mut at, mut out, mut runtime) =
        (None, None, None, None, None, None, None);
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
    let output = out.map(|out| Output::create(Path::new(out))).transpose()?;
    let mut output = output;
    let mut scenarios = input::game_set(Path::new(directory), b'S')?;
    let images = input::game_set(Path::new(directory), b'G')?;
    let mut vm = Vm::new(limit)?;
    let automatic_runtime = [
        Path::new(directory).join("SYSTEM35.EXE"),
        Path::new(directory).join("..").join("SYSTEM35.EXE"),
    ]
    .into_iter()
    .find(|path| path.is_file());
    let runtime = runtime.map(Path::new).or(automatic_runtime.as_deref());
    let marker = runtime
        .map(|path| -> Result<_> {
            let mut bytes = Vec::new();
            File::open(path)?.take(274433).read_to_end(&mut bytes)?;
            system35_host::runtime::wait_marker(&bytes)
                .map_err(|error| format!("{}: {error}", path.display()).into())
        })
        .transpose()?;
    let window = Window::new().map_err(platform)?;
    let started = system35_desktop::ticks();
    let baseline = baseline.unwrap_or(started);
    let seed = seed.unwrap_or(baseline);
    let clock = Clock { started, baseline };
    let mut environment = TextHost::new(seed, baseline);
    if let Some(file) = input_file {
        environment.load_input(file)?;
    }
    let mut scene = Scene::new()?;
    scene.set_font(font.unwrap_or("MS PGothic"))?;
    let mut host = PlayHost {
        environment,
        window,
        clock,
        scene,
        images,
        shown: None,
        failure: None,
        break_wait: true,
        title: at == Some(At::Title),
        title_reached: false,
        menu: None,
        highlighted: None,
        trace,
        location: Location { page: 0, offset: 0 },
        keys: KeyRepeat::default(),
        last_pointer: None,
        marker,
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
