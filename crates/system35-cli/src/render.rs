use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::path::Path;
use std::time::Instant;

use system35_core::ald::ArchiveSet;
use system35_core::image;
use system35_core::sco::{ExecutablePage, Opcode};
use system35_core::vm::{
    ChoiceOption, DEFAULT_STEP_LIMIT, ErrorKind, Event, GraphicResult, Host, Location, TextDraw, Vm,
};
use system35_host::{Error, Scene};

use crate::{Result, input, runner::TextHost};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum At {
    Title,
    Message(usize),
    Choice(usize),
    Pc { location: Location, visit: usize },
}

impl At {
    pub(super) fn parse(value: &str) -> Result<Self> {
        let positive = |value: &str| {
            value
                .parse::<usize>()
                .ok()
                .filter(|&n| n > 0)
                .ok_or("checkpoint count must be positive")
        };
        if value == "title" {
            return Ok(Self::Title);
        }
        if let Some(value) = value.strip_prefix("message:") {
            return Ok(Self::Message(positive(value)?));
        }
        if let Some(value) = value.strip_prefix("choice:") {
            return Ok(Self::Choice(positive(value)?));
        }
        if let Some(value) = value.strip_prefix("pc:") {
            let mut fields = value.split(':');
            let page = fields
                .next()
                .and_then(|v| v.parse().ok())
                .ok_or("invalid checkpoint page")?;
            let offset = fields
                .next()
                .and_then(|v| v.strip_prefix("0x"))
                .and_then(|v| u32::from_str_radix(v, 16).ok())
                .ok_or("checkpoint offset requires 0x")?;
            let visit = fields.next().map(positive).transpose()?.unwrap_or(1);
            if fields.next().is_some() {
                return Err("too many checkpoint fields".into());
            }
            return Ok(Self::Pc {
                location: Location { page, offset },
                visit,
            });
        }
        Err("expected title, message:N, choice:N or pc:P:0xOFFSET[:VISIT]".into())
    }
}

struct RenderHost {
    environment: TextHost,
    scene: Scene,
    images: ArchiveSet<crate::files::GameFile>,
    failure: Option<Error>,
    title: bool,
    reached: bool,
    /// The one-based menu to highlight and the zero-based option.
    highlight: Option<(usize, usize)>,
    menus: usize,
}

impl RenderHost {
    fn effect(
        &mut self,
        result: std::result::Result<(), Error>,
    ) -> std::result::Result<(), ErrorKind> {
        result.map_err(|error| {
            self.failure = Some(error);
            ErrorKind::HostUnavailable("graphics")
        })
    }
}

/// The original shows a dialog for this; the CLI reports it on stderr.
pub(super) fn report_unavailable_effect(scene: &mut Scene) {
    if let Some(effect) = scene.take_unavailable_effect() {
        eprintln!("notice: CE effect {effect} is unavailable in this runtime");
    }
}

impl Host for RenderHost {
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
        _: Option<&[u8]>,
    ) -> std::result::Result<GraphicResult, ErrorKind> {
        let images = &mut self.images;
        let result = self.scene.command(op, values, |id| load_image(images, id));
        report_unavailable_effect(&mut self.scene);
        result.map_err(|error| {
            let kind = if matches!(error, Error::Unsupported(_)) {
                ErrorKind::Unimplemented(op)
            } else {
                ErrorKind::HostUnavailable("graphics")
            };
            self.failure = Some(error);
            kind
        })
    }
    fn text(&mut self, draw: &TextDraw) -> std::result::Result<(), ErrorKind> {
        let result = self.scene.text(draw);
        self.effect(result)
    }
    fn menu(&mut self, options: &[ChoiceOption]) -> std::result::Result<(), ErrorKind> {
        let result = self.scene.menu(options).and_then(|()| {
            self.menus += 1;
            match self.highlight {
                Some((menu, index)) if menu == self.menus && index < options.len() => {
                    self.scene.highlight(index)
                }
                Some((menu, _)) if menu == self.menus => Err(Error::Bounds("menu highlight")),
                _ => Ok(()),
            }
        });
        self.effect(result)
    }
    fn menu_closed(&mut self) -> std::result::Result<(), ErrorKind> {
        let result = self.scene.menu_closed();
        self.effect(result)
    }
    fn text_cleared(&mut self) -> std::result::Result<(), ErrorKind> {
        let result = self.scene.clear_message(true);
        self.effect(result)
    }
    fn ticks(&self) -> u32 {
        self.environment.ticks()
    }
    fn advance(&mut self, ms: u32) {
        self.environment.advance(ms);
    }
    fn random(&mut self, upper: u16) -> u16 {
        self.environment.random(upper)
    }
    fn timer(&mut self, at: Location, elapsed: u16) -> u16 {
        self.environment.timer(at, elapsed)
    }
    fn desktop(&mut self) -> std::result::Result<[u16; 3], ErrorKind> {
        self.environment.desktop()
    }
    fn key(&mut self, mode: u16) -> std::result::Result<u16, ErrorKind> {
        self.environment.key(mode)
    }
    fn pointer(&mut self, at: Location) -> std::result::Result<[u16; 3], ErrorKind> {
        if self.title {
            self.reached = true;
            return Ok([0; 3]);
        }
        self.environment.pointer(at)
    }
}

pub(super) fn load_image(
    images: &mut ArchiveSet<crate::files::GameFile>,
    id: u16,
) -> std::result::Result<Option<image::IndexedImage>, Error> {
    let Some(link) = id.checked_sub(1) else {
        return Ok(None);
    };
    let Some(index) = images
        .entries()
        .position(|entry| entry.link.index == usize::from(link))
    else {
        return Ok(None);
    };
    let length = usize::try_from(
        images
            .entry(index)
            .ok_or(Error::Bounds("image entry"))?
            .size,
    )
    .map_err(|_| Error::Bounds("image file size"))?;
    if length > image::MAX_PIXELS * 2 + 4096 {
        return Err(Error::Bounds("image file size"));
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length)
        .map_err(|_| Error::Allocation)?;
    images
        .write_entry(index, &mut bytes)
        .map_err(|error| Error::Io(std::io::Error::other(error)))?;
    image::decode(&bytes).map(Some).map_err(Error::Image)
}

pub fn run(args: &[OsString]) -> Result<u8> {
    let Some((directory, args)) = args.split_first() else {
        return Err(crate::USAGE.into());
    };
    let (mut at, mut out, mut input_file, mut choices, mut font, mut highlight) =
        (None, None, None, None, None, None);
    let (mut seed, mut baseline, mut step_limit) = (1, 0, DEFAULT_STEP_LIMIT);
    let (mut trace, mut music) = (false, None);
    let mut seen = std::collections::HashSet::new();
    let mut args = args.iter();
    while let Some(option) = args.next() {
        if !seen.insert(option) {
            return Err(format!("repeated {}", option.to_string_lossy()).into());
        }
        if option == "--trace" {
            trace = true;
            continue;
        }
        let value = args.next().ok_or("render option requires a value")?;
        let text = || value.to_str().ok_or("render option requires Unicode text");
        match option.to_str() {
            Some("--at") => at = Some(At::parse(text()?)?),
            Some("--out") => out = Some(value),
            Some("--input") => input_file = Some(value),
            Some("--music") => music = Some(value),
            Some("--font") => font = Some(text()?),
            Some("--seed") => {
                seed = text()?
                    .parse()
                    .map_err(|_| "--seed must be a u32 integer")?
            }
            Some("--clock-baseline") => {
                baseline = text()?
                    .parse()
                    .map_err(|_| "--clock-baseline must be a u32 integer")?
            }
            Some("--step-limit") => {
                step_limit = text()?
                    .parse()
                    .map_err(|_| "--step-limit must be positive")?
            }
            Some("--highlight") => {
                highlight = Some(
                    text()?
                        .parse::<usize>()
                        .ok()
                        .and_then(|value| value.checked_sub(1))
                        .ok_or("--highlight must be positive")?,
                )
            }
            Some("--choices") => {
                choices = Some(
                    text()?
                        .split(',')
                        .map(|value| {
                            if value == "cancel" {
                                Ok(0)
                            } else {
                                value
                                    .parse::<usize>()
                                    .ok()
                                    .filter(|&n| n != 0)
                                    .ok_or("--choices requires positive numbers or cancel")
                            }
                        })
                        .collect::<std::result::Result<VecDeque<_>, _>>()?,
                );
            }
            _ => return Err(format!("unknown render option {}", option.to_string_lossy()).into()),
        }
    }
    let at = at.ok_or("render requires --at")?;
    let highlight = match (highlight, &at) {
        (None, _) => None,
        (Some(option), At::Choice(menu)) => Some((*menu, option)),
        (Some(_), _) => return Err("--highlight requires --at choice:N".into()),
    };
    let out = Path::new(out.ok_or("render requires --out")?);
    if !out
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| extension.eq_ignore_ascii_case("png"))
    {
        return Err("--out requires a .png filename".into());
    }
    let output = Output::create(out)?;
    let started = Instant::now();
    let files = crate::files::GameFiles::open(Path::new(directory))?;
    let mut host = RenderHost {
        environment: TextHost::new(seed, baseline),
        scene: Scene::new()?,
        images: input::game_set(&files, b'G')?,
        failure: None,
        title: at == At::Title,
        reached: false,
        highlight,
        menus: 0,
    };
    host.scene.set_font(font.unwrap_or("MS PGothic"))?;
    host.environment.audio = Some(crate::audio::Assets::open(
        &files,
        music.map(Path::new),
        trace,
    )?);
    if let Some(file) = input_file {
        host.environment.load_input(file)?;
    }
    let mut archives = input::game_set(&files, b'S')?;
    let mut vm = Vm::new(step_limit)?;
    let (mut messages, mut menus, mut visits) = (0, 0, 0);
    let mut check_pc = true;
    loop {
        let page_id = vm.page();
        let index = archives
            .entries()
            .position(|entry| entry.link.index == page_id as usize)
            .ok_or("missing scenario ALD link")?;
        let length = archives
            .entry(index)
            .ok_or("scenario entry disappeared")?
            .size;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(usize::try_from(length)?)?;
        archives.write_entry(index, &mut bytes)?;
        let page = ExecutablePage::decode(&bytes)?;
        while vm.page() == page_id {
            vm.settle(&mut host)?;
            if check_pc
                && let At::Pc { location, visit } = at
                && location
                    == (Location {
                        page: vm.page(),
                        offset: vm.offset().unwrap_or(page.header.header_size),
                    })
            {
                visits += 1;
                if visits == visit {
                    host.reached = true;
                }
            }
            if host.reached {
                break;
            }
            let event = vm.step(&page, &mut host).map_err(|error| {
                if let Some(detail) = host.failure.take() {
                    format!("{error}: {detail}")
                } else {
                    error.to_string()
                }
            })?;
            check_pc = vm.last_instruction().is_some();
            match event {
                Event::Message { .. } => {
                    messages += 1;
                    host.reached = at == At::Message(messages);
                }
                Event::Choice { .. } => {
                    menus += 1;
                    host.reached = at == At::Choice(menus);
                    if !host.reached {
                        let answer = choices
                            .as_mut()
                            .and_then(VecDeque::pop_front)
                            .ok_or("render choices exhausted before checkpoint")?;
                        vm.choose(answer)?;
                    }
                }
                Event::Halt => return Err("scenario halted before render checkpoint".into()),
                _ => {}
            }
        }
        if host.reached {
            break;
        }
    }
    let frame = host.scene.frame()?;
    output.finish(&frame)?;
    eprintln!(
        "rendered: {}x{} instructions={} messages={} choices={} seed={} clock-baseline={} font={} elapsed-ms={:.3}",
        frame.width,
        frame.height,
        vm.coverage().instructions,
        messages,
        menus,
        seed,
        baseline,
        host.scene.font_face(),
        started.elapsed().as_secs_f64() * 1000.0
    );
    let stubs: u64 = vm
        .coverage()
        .commands
        .iter()
        .map(|command| command.stubbed)
        .sum();
    eprintln!("graphics: stub-calls={stubs}");
    if !host.scene.missing_images().is_empty() {
        eprintln!(
            "graphics: missing-image-ids={:?}",
            host.scene.missing_images()
        );
    }
    Ok(0)
}

/// The PNG is created before the VM runs, so an unusable path fails at
/// once. A render that does not finish removes the file again.
pub(super) struct Output<'a> {
    path: &'a Path,
    file: Option<File>,
    written: bool,
}

impl<'a> Output<'a> {
    pub(super) fn create(path: &'a Path) -> Result<Self> {
        match OpenOptions::new().write(true).create_new(true).open(path) {
            Ok(file) => Ok(Self {
                path,
                file: Some(file),
                written: false,
            }),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                Err(format!("render output already exists: {}", path.display()).into())
            }
            Err(error) => {
                Err(format!("cannot create render output {}: {error}", path.display()).into())
            }
        }
    }

    pub(super) fn finish(mut self, frame: &system35_host::Frame) -> Result<()> {
        let file = self.file.take().ok_or("render output already written")?;
        frame.write_png(file)?;
        self.written = true;
        Ok(())
    }
}

impl Drop for Output<'_> {
    fn drop(&mut self) {
        if !self.written {
            self.file = None;
            let _ = std::fs::remove_file(self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checkpoints_require_positive_counts_and_explicit_hex_offsets() {
        for value in [
            "message:0",
            "choice:0",
            "pc:2:30",
            "pc:2:0x30:0",
            "pc:2:0x30:1:x",
            "unknown",
        ] {
            assert!(At::parse(value).is_err(), "{value}");
        }
        assert_eq!(
            At::parse("pc:2:0x30:3").unwrap(),
            At::Pc {
                location: Location {
                    page: 2,
                    offset: 0x30
                },
                visit: 3
            }
        );
        assert_eq!(At::parse("message:4").unwrap(), At::Message(4));
    }
}
