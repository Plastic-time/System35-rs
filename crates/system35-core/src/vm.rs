//! Incremental execution of decoded S350 pages. See `docs/formats/vm.md`.

pub mod audio;
mod memory;
pub mod save;
mod text;

use std::fmt;

use crate::sco::{self, ExecutablePage, InstructionKind, Opcode, Operand};
use memory::Memory;

pub const DEFAULT_STEP_LIMIT: u64 = 1_000_000;
const STACK_BYTES: usize = 8192;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Location {
    /// Zero-based ALD link, as in the SCO header and disassembler.
    pub page: u32,
    pub offset: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ErrorKind {
    Decode(sco::Error),
    WrongPage(u32),
    InvalidInstruction,
    Operand,
    Expression,
    Bounds(&'static str),
    HostUnavailable(&'static str),
    Allocation(&'static str),
    Stack(&'static str),
    StepLimit(u64),
    Unimplemented(Opcode),
    Choice(usize),
    Save(crate::asd::Error),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Error {
    pub location: Location,
    pub kind: ErrorKind,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "VM page {} at 0x{:08x}: ",
            self.location.page, self.location.offset
        )?;
        match &self.kind {
            ErrorKind::Decode(error) => error.fmt(f),
            ErrorKind::WrongPage(page) => write!(f, "loaded page {page} does not match the cursor"),
            ErrorKind::InvalidInstruction => f.write_str("cursor is not an instruction boundary"),
            ErrorKind::Operand => f.write_str("invalid decoded operands"),
            ErrorKind::Expression => f.write_str("invalid expression or variable index"),
            ErrorKind::Bounds(field) => write!(f, "out of bounds: {field}"),
            ErrorKind::HostUnavailable(capability) => write!(f, "host unavailable: {capability}"),
            ErrorKind::Allocation(field) => write!(f, "cannot allocate {field}"),
            ErrorKind::Stack(reason) => write!(f, "invalid call stack: {reason}"),
            ErrorKind::StepLimit(limit) => write!(f, "{limit} steps without a message or choice"),
            ErrorKind::Unimplemented(opcode) => write!(f, "unimplemented command {opcode}"),
            ErrorKind::Choice(index) => write!(f, "invalid choice number {index}"),
            ErrorKind::Save(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

/// Platform effects and environmental values are supplied by the caller.
pub trait Host {
    /// ZZ0 requests the same confirmation as the window's close command.
    /// Headless hosts stop immediately; a cancelled dialog continues the SCO.
    fn request_quit(&mut self) -> Result<bool, ErrorKind> {
        Ok(true)
    }
    /// None selects a VM-local store, used by deterministic replay hosts.
    fn save_store(&mut self) -> Option<&mut dyn save::Store> {
        None
    }
    fn save_notice(&mut self, _: &str) {}
    /// LD asks whether a saved PC or return address names an existing
    /// scenario page and offset before anything is restored.
    fn scenario_location(&mut self, _: Location) -> bool {
        true
    }
    fn restore_graphics(&mut self, _: &[u8; crate::asd::GRAPHICS_BYTES]) -> Result<(), ErrorKind> {
        Ok(())
    }
    fn command(&mut self, opcode: Opcode, values: &[u16], text: Option<&[u8]>);
    /// Apply a drawing command, retaining a stub in hosts without graphics.
    fn graphics(
        &mut self,
        _: Opcode,
        _: &[u16],
        _: Option<&[u8]>,
    ) -> Result<GraphicResult, ErrorKind> {
        Ok(GraphicResult::Stub)
    }
    /// A complete scanner buffer, including visible messages and offscreen text.
    fn text(&mut self, _: &TextDraw) -> Result<(), ErrorKind> {
        Ok(())
    }
    fn menu(&mut self, _: &[ChoiceOption]) -> Result<(), ErrorKind> {
        Ok(())
    }
    fn menu_closed(&mut self) -> Result<(), ErrorKind> {
        Ok(())
    }
    fn text_cleared(&mut self) -> Result<(), ErrorKind> {
        Ok(())
    }
    fn ticks(&self) -> u32;
    fn advance(&mut self, milliseconds: u32);
    /// Y3's 60-Hz wait. Special values select whether input may end a wait.
    /// Text-only hosts retain their immediate virtual-clock behavior.
    fn wait(&mut self, frames: u16) -> Result<u16, ErrorKind> {
        if !matches!(frames, 10000 | 10001) {
            self.advance(1000 * u32::from(frames) / 60);
        }
        Ok(0)
    }
    fn random(&mut self, upper: u16) -> u16;
    /// Override an environmental measurement at a timer-read instruction.
    fn timer(&mut self, _: Location, elapsed: u16) -> u16 {
        elapsed
    }
    fn draw(&mut self, _: &TextDraw) {}
    fn desktop(&mut self) -> Result<[u16; 3], ErrorKind> {
        Err(ErrorKind::HostUnavailable("desktop metrics"))
    }
    /// Logical client coordinates and the native button mask (16 left, 32 right).
    fn pointer(&mut self, _: Location) -> Result<[u16; 3], ErrorKind> {
        Err(ErrorKind::HostUnavailable("pointer input"))
    }
    /// An outside-client sample leaves IM's destinations and v0 untouched.
    fn pointer_sample(&mut self, location: Location) -> Result<PointerSample, ErrorKind> {
        self.pointer(location).map(PointerSample::Position)
    }
    fn key(&mut self, _: u16) -> Result<u16, ErrorKind> {
        Err(ErrorKind::HostUnavailable("key input"))
    }
    /// A live host pumps events at input polls and may await the player.
    /// Such polls are progress boundaries for the silent-loop budget.
    fn live_input(&self) -> bool {
        false
    }
    /// Metadata for a virtual audio source. No physical device is opened.
    fn audio_source(&mut self, _: audio::Source) -> Result<Option<audio::SourceInfo>, ErrorKind> {
        Ok(None)
    }
    fn audio_trace(&mut self, _: &audio::Trace) {}
    /// Cut a replaced voice before the host performs source metadata I/O.
    fn audio_prepare(&mut self, _: &audio::Trace) -> Result<(), ErrorKind> {
        Ok(())
    }
    fn audio_status(&mut self) -> Result<Option<audio::LiveStatus>, ErrorKind> {
        Ok(None)
    }
    /// Dispatch one queued completion at a native message-pump boundary.
    fn audio_pump(&mut self, _: Location, _: u64) -> Result<(), ErrorKind> {
        Ok(())
    }
    fn audio_wait(&mut self, milliseconds: u32) -> Result<(), ErrorKind> {
        self.advance(milliseconds);
        Ok(())
    }
    /// Capabilities of the host's software PCM output, without querying a device.
    fn audio_capabilities(&mut self) -> audio::Capabilities {
        audio::Capabilities::default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerSample {
    /// Active window, pointer outside its client: retain x, y and v0.
    Unchanged,
    /// Inactive window: retain x and y, but clear v0.
    Inactive,
    Position([u16; 3]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphicResult {
    Stub,
    Done,
    /// Some drawing commands also return a word in variable zero.
    Value(u16),
    /// A successful G load also updates the array selected by ZG.
    ImageLoaded(u16),
}

#[derive(Debug, PartialEq, Eq)]
pub struct TextDraw {
    pub location: Location,
    pub bytes: Vec<u8>,
    pub x: u16,
    pub y: u16,
    pub window: u16,
    pub compact: bool,
}

#[derive(Debug)]
pub struct ChoiceOption {
    pub target: u32,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy)]
pub enum TraceKind {
    Command(Opcode),
    Message,
}

#[derive(Debug, Clone, Copy)]
pub struct Trace {
    pub location: Location,
    pub kind: TraceKind,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Continue,
    /// Bytes retain the scenario's encoding, including compact kana.
    Message {
        location: Location,
        bytes: Vec<u8>,
        compact: bool,
    },
    Draw(TextDraw),
    Choice {
        location: Location,
    },
    Halt,
}

#[derive(Debug)]
pub struct CommandCount {
    pub opcode: Opcode,
    pub executed: u64,
    pub stubbed: u64,
    pub unimplemented: u64,
}

#[derive(Debug, Default)]
pub struct Coverage {
    pub instructions: u64,
    pub commands: Vec<CommandCount>,
    pub messages: u64,
    pub draws: u64,
    pub choices: u64,
}

impl Coverage {
    fn record(&mut self, opcode: Opcode) -> Result<usize, ErrorKind> {
        let index = if let Some(index) = self
            .commands
            .iter()
            .position(|count| count.opcode == opcode)
        {
            index
        } else {
            self.commands
                .try_reserve(1)
                .map_err(|_| ErrorKind::Allocation("command counters"))?;
            self.commands.push(CommandCount {
                opcode,
                executed: 0,
                stubbed: 0,
                unimplemented: 0,
            });
            self.commands.len() - 1
        };
        self.commands[index].executed += 1;
        Ok(index)
    }
}

enum Frame {
    Call { location: Location, page_call: bool },
    Words { values: Vec<u16>, base: u16 },
}

pub struct Vm {
    page: u32,
    offset: Option<u32>,
    memory: Memory,
    saves: save::MemoryStore,
    save_title: [u8; 32],
    saved_graphics: [u8; crate::asd::GRAPHICS_BYTES],
    stack_reserved: u16,
    stack: Vec<Frame>,
    stack_bytes: usize,
    data: Option<Location>,
    timer_start: u32,
    steps_without_message: u64,
    step_limit: u64,
    coverage: Coverage,
    text: text::Text,
    choice_open: bool,
    choice_target: Option<u32>,
    options: Vec<ChoiceOption>,
    waiting: Option<Location>,
    menu_closed: Option<Location>,
    image_counter: Option<u16>,
    trace: Option<Trace>,
    audio: audio::State,
}

impl Vm {
    pub fn new(step_limit: u64) -> Result<Self, Error> {
        let location = Location { page: 0, offset: 0 };
        if step_limit == 0 {
            return Err(Error {
                location,
                kind: ErrorKind::Bounds("zero step limit"),
            });
        }
        Ok(Self {
            page: 0,
            offset: None,
            memory: Memory::new().map_err(|kind| Error { location, kind })?,
            saves: save::MemoryStore::default(),
            save_title: {
                let mut title = [0; 32];
                title[..10].copy_from_slice(b"System 3.5");
                title
            },
            saved_graphics: crate::asd::default_graphics(),
            stack_reserved: 0,
            stack: Vec::new(),
            stack_bytes: 0,
            data: None,
            timer_start: 0,
            steps_without_message: 0,
            step_limit,
            coverage: Coverage::default(),
            text: text::Text::new(),
            choice_open: false,
            choice_target: None,
            options: Vec::new(),
            waiting: None,
            menu_closed: None,
            image_counter: None,
            trace: None,
            audio: audio::State::default(),
        })
    }

    pub fn page(&self) -> u32 {
        self.page
    }
    pub fn offset(&self) -> Option<u32> {
        self.offset
    }
    /// Resolve a pending page-call cursor from the real header without
    /// executing an instruction or advancing any host service.
    pub fn enter_page(&mut self, page: &ExecutablePage<'_>) -> Result<(), ErrorKind> {
        if page.header.page_id != self.page {
            return Err(ErrorKind::WrongPage(page.header.page_id));
        }
        self.offset.get_or_insert(page.header.header_size);
        Ok(())
    }
    pub fn coverage(&self) -> &Coverage {
        &self.coverage
    }

    pub fn variable(&self, index: u16) -> Result<u16, ErrorKind> {
        self.memory.read(index)
    }

    pub fn options(&self) -> &[ChoiceOption] {
        &self.options
    }
    pub fn last_instruction(&self) -> Option<Trace> {
        self.trace
    }
    pub fn audio(&self) -> &audio::State {
        &self.audio
    }

    /// Finish a choice's host effects without executing the next instruction.
    pub fn settle(&mut self, host: &mut impl Host) -> Result<(), Error> {
        let location = self.menu_closed.unwrap_or(Location {
            page: self.page,
            offset: self.offset.unwrap_or(0),
        });
        self.settle_inner(host)
            .map_err(|kind| Error { location, kind })
    }

    fn settle_inner(&mut self, host: &mut impl Host) -> Result<(), ErrorKind> {
        if let Some(location) = self.menu_closed {
            host.menu_closed()?;
            self.menu_closed = None;
            self.pump_audio(host, location)?;
        }
        Ok(())
    }

    pub fn choose(&mut self, number: usize) -> Result<(), Error> {
        let location = self.waiting.ok_or(Error {
            location: Location {
                page: self.page,
                offset: self.offset.unwrap_or(0),
            },
            kind: ErrorKind::Choice(number),
        })?;
        if number != 0 {
            let option = number
                .checked_sub(1)
                .and_then(|index| self.options.get(index))
                .ok_or(Error {
                    location,
                    kind: ErrorKind::Choice(number),
                })?;
            self.offset = Some(option.target);
        }
        self.options.clear();
        self.waiting = None;
        self.menu_closed = Some(location);
        self.steps_without_message = 0;
        Ok(())
    }

    pub fn step(
        &mut self,
        page: &ExecutablePage<'_>,
        host: &mut impl Host,
    ) -> Result<Event, Error> {
        self.trace = None;
        let location = Location {
            page: self.page,
            offset: self.offset.unwrap_or(page.header.header_size),
        };
        self.audio
            .synchronize(host)
            .map_err(|kind| Error { location, kind })?;
        if page.header.page_id != self.page {
            return Err(Error {
                location,
                kind: ErrorKind::WrongPage(page.header.page_id),
            });
        }
        self.settle(host)?;
        let event = self
            .step_inner(page, host, location)
            .map_err(|kind| Error { location, kind })?;
        // The native epilogue belongs to a completed handler, not scanner text
        // or the extra event which flushes a message before that handler.
        if !matches!(event, Event::Halt)
            && self.waiting.is_none()
            && self
                .trace
                .is_some_and(|trace| matches!(trace.kind, TraceKind::Command(_)))
        {
            self.pump_audio(host, location)
                .map_err(|kind| Error { location, kind })?;
        }
        Ok(event)
    }

    fn pump_audio(&mut self, host: &mut impl Host, location: Location) -> Result<(), ErrorKind> {
        self.audio.synchronize(host)?;
        self.audio.pump_effect(host)?;
        host.audio_pump(location, self.audio.milliseconds())
    }

    fn step_inner(
        &mut self,
        page: &ExecutablePage<'_>,
        host: &mut impl Host,
        location: Location,
    ) -> Result<Event, ErrorKind> {
        if let Some(location) = self.waiting {
            return Ok(Event::Choice { location });
        }
        if !self.choice_open
            && !self.text.bytes.is_empty()
            && !page
                .continues_message(location.offset)
                .map_err(ErrorKind::Decode)?
        {
            let visible = self.text.visible();
            let x = self.text.x;
            let y = self.text.y;
            let (origin, bytes) = self.text.take()?;
            self.text.advance(&bytes);
            let draw = TextDraw {
                location: origin,
                bytes,
                x,
                y,
                window: self.text.window,
                compact: self.text.compact,
            };
            host.text(&draw)?;
            if visible {
                self.steps_without_message = 0;
                self.coverage.messages += 1;
                return Ok(Event::Message {
                    location: origin,
                    bytes: draw.bytes,
                    compact: self.text.compact,
                });
            }
            self.coverage.draws += 1;
            host.draw(&draw);
            return Ok(Event::Draw(draw));
        }
        if self.steps_without_message >= self.step_limit {
            return Err(ErrorKind::StepLimit(self.step_limit));
        }
        let instruction = page
            .instruction(location.offset, self.choice_open, |index| {
                self.memory.read(index).ok()
            })
            .map_err(ErrorKind::Decode)?;
        self.steps_without_message += 1;
        self.coverage.instructions += 1;
        host.advance(1);
        self.offset = Some(
            location
                .offset
                .checked_add(
                    u32::try_from(instruction.raw.len())
                        .map_err(|_| ErrorKind::Bounds("instruction size"))?,
                )
                .ok_or(ErrorKind::Bounds("instruction end"))?,
        );
        match instruction.kind {
            InstructionKind::Message { bytes, .. } => {
                self.trace = Some(Trace {
                    location,
                    kind: TraceKind::Message,
                });
                self.text.append(location, bytes)?;
                Ok(Event::Continue)
            }
            InstructionKind::Command { opcode, operands } => {
                self.trace = Some(Trace {
                    location,
                    kind: TraceKind::Command(opcode),
                });
                let index = self.coverage.record(opcode)?;
                if opcode.bytes() == b"ZZ\0" {
                    return Ok(if host.request_quit()? {
                        Event::Halt
                    } else {
                        Event::Continue
                    });
                }
                match self.execute(page, host, opcode, &operands) {
                    Ok(stubbed) => {
                        self.coverage.commands[index].stubbed += u64::from(stubbed);
                        if let Some(location) = self.waiting {
                            Ok(Event::Choice { location })
                        } else {
                            Ok(Event::Continue)
                        }
                    }
                    Err(kind) => {
                        if matches!(kind, ErrorKind::Unimplemented(_)) {
                            self.coverage.commands[index].unimplemented += 1;
                        }
                        Err(kind)
                    }
                }
            }
            _ => Err(ErrorKind::InvalidInstruction),
        }
    }

    fn value(&self, operands: &[Operand<'_>], index: usize) -> Result<u16, ErrorKind> {
        match operands.get(index) {
            Some(Operand::Expression(expression)) => expression
                .evaluate(|index| self.memory.read(index).ok())
                .ok_or(ErrorKind::Expression),
            Some(Operand::Byte(value)) => Ok(u16::from(*value)),
            _ => Err(ErrorKind::Operand),
        }
    }

    fn push(&mut self, page_call: bool) -> Result<(), ErrorKind> {
        let bytes = if page_call { 13 } else { 7 };
        if self.stack_bytes + bytes > STACK_BYTES {
            return Err(ErrorKind::Stack("overflow"));
        }
        self.stack
            .try_reserve(1)
            .map_err(|_| ErrorKind::Allocation("call stack"))?;
        self.stack.push(Frame::Call {
            location: Location {
                page: self.page,
                offset: self.offset.ok_or(ErrorKind::InvalidInstruction)?,
            },
            page_call,
        });
        self.stack_bytes += bytes;
        Ok(())
    }

    fn pop(&mut self, page_call: bool) -> Result<(), ErrorKind> {
        if self.stack.is_empty() {
            return Err(ErrorKind::Stack("empty return"));
        }
        let Some(Frame::Call {
            location,
            page_call: saved_page_call,
        }) = self.stack.last()
        else {
            return Err(ErrorKind::Stack("empty return or non-call marker"));
        };
        if *saved_page_call != page_call {
            return Err(ErrorKind::Stack("return marker mismatch"));
        }
        self.page = location.page;
        self.offset = Some(location.offset);
        self.stack.pop();
        self.stack_bytes -= if page_call { 13 } else { 7 };
        Ok(())
    }

    fn execute(
        &mut self,
        page: &ExecutablePage<'_>,
        host: &mut impl Host,
        opcode: Opcode,
        operands: &[Operand<'_>],
    ) -> Result<bool, ErrorKind> {
        match opcode.bytes() {
            b"IK" => {
                let mode = self.value(operands, 0)?;
                if !matches!(mode, 0..=3 | 6) {
                    return Err(ErrorKind::Unimplemented(opcode));
                }
                self.memory.write(0, host.key(mode)?)?;
                if host.live_input() {
                    self.steps_without_message = 0;
                }
                host.command(opcode, &[mode], None);
                return Ok(true);
            }
            b"US" => {
                let base = reference(operands, 0)?;
                let count = usize::from(self.value(operands, 1)?);
                let size = 2 * count + 5;
                if self.stack_bytes + size > STACK_BYTES {
                    return Err(ErrorKind::Stack("overflow"));
                }
                let mut values = Vec::new();
                values
                    .try_reserve_exact(count)
                    .map_err(|_| ErrorKind::Allocation("saved words"))?;
                values.extend_from_slice(self.memory.words(base, count)?);
                self.stack
                    .try_reserve(1)
                    .map_err(|_| ErrorKind::Allocation("saved words marker"))?;
                self.stack.push(Frame::Words { values, base });
                self.stack_bytes += size;
            }
            b"UG" => {
                let base = reference(operands, 0)?;
                let count = self.value(operands, 1)?;
                let Some(Frame::Words { values, .. }) = self.stack.last_mut() else {
                    return Err(ErrorKind::Stack("missing saved words marker"));
                };
                if count == 0 {
                    self.memory.words(base, 0)?;
                    if values.is_empty() {
                        self.stack.pop();
                        self.stack_bytes -= 5;
                    }
                    return Ok(false);
                }
                let copied = usize::from(count).min(values.len());
                if copied == 0 {
                    return Err(ErrorKind::Stack("empty saved words restore"));
                }
                let start = values.len() - copied;
                self.memory
                    .write_words_before(base.wrapping_add(count), &values[start..])?;
                values.truncate(start);
                self.stack_bytes -= 2 * copied;
                if values.is_empty() {
                    self.stack.pop();
                    self.stack_bytes -= 5;
                }
            }
            b"IM" => {
                let location = self.trace.ok_or(ErrorKind::InvalidInstruction)?.location;
                match host.pointer_sample(location)? {
                    PointerSample::Position([x, y, buttons]) => {
                        self.memory.write(reference(operands, 0)?, x)?;
                        self.memory.write(reference(operands, 1)?, y)?;
                        self.memory.write(0, buttons)?;
                    }
                    PointerSample::Inactive => self.memory.write(0, 0)?,
                    PointerSample::Unchanged => {}
                }
                if host.live_input() {
                    self.steps_without_message = 0;
                }
                return Ok(true);
            }
            b"ZZ\x01" => self.memory.write(reference(operands, 0)?, 1)?,
            b"ZZ\x03" => {
                self.memory
                    .write_words(reference(operands, 0)?, &host.desktop()?)?;
                return Ok(true);
            }
            b"ZZ\x08" => self.memory.write(reference(operands, 0)?, u16::MAX)?,
            b"$" => {
                if self.choice_open {
                    if self.options.len() >= 15 {
                        return Err(ErrorKind::Bounds("native choice count"));
                    }
                    if self.text.origin.is_none() {
                        self.text.origin =
                            Some(self.trace.ok_or(ErrorKind::InvalidInstruction)?.location);
                    }
                    let (_, bytes) = self.text.take()?;
                    self.options
                        .try_reserve(1)
                        .map_err(|_| ErrorKind::Allocation("choice options"))?;
                    self.options.push(ChoiceOption {
                        target: self.choice_target.take().ok_or(ErrorKind::Operand)?,
                        bytes,
                    });
                    self.choice_open = false;
                } else {
                    self.choice_target = Some(target(operands, 0)?);
                    self.choice_open = true;
                }
            }
            b"]" => {
                if !self.options.is_empty() {
                    host.menu(&self.options)?;
                    self.waiting = Some(self.trace.ok_or(ErrorKind::InvalidInstruction)?.location);
                    self.coverage.choices += 1;
                }
            }
            b"!" => {
                let value = self.value(operands, 1)?;
                self.memory.write(reference(operands, 0)?, value)?;
            }
            b"@" => self.offset = Some(target(operands, 0)?),
            b"{" => {
                if self.value(operands, 0)? == 0 {
                    self.offset = Some(target(operands, 1)?);
                }
            }
            b"}" => {
                if self.value(operands, 0)? as u8 == 0 {
                    let skip = u32::from(self.value(operands, 1)?);
                    self.offset = Some(
                        self.offset
                            .and_then(|offset| offset.checked_add(skip))
                            .ok_or(ErrorKind::Bounds("relative jump"))?,
                    );
                }
            }
            b"\\" => {
                let target = target(operands, 0)?;
                if target == 0 {
                    self.pop(false)?;
                } else {
                    self.push(false)?;
                    self.offset = Some(target);
                }
            }
            b"%" => {
                let page = self.value(operands, 0)?;
                if page == 0 {
                    self.pop(true)?;
                } else {
                    self.push(true)?;
                    self.page = u32::from(page);
                    self.offset = None;
                }
            }
            b"&" => {
                self.page = u32::from(self.value(operands, 0)?.wrapping_add(1))
                    .checked_sub(1)
                    .ok_or(ErrorKind::Bounds("wrapped native page number"))?;
                self.offset = None;
            }
            b"DC" => {
                let slot = self.value(operands, 0)?;
                let count = self.value(operands, 1)?;
                let save = self.value(operands, 2)?;
                self.memory.allocate(slot, count)?;
                self.memory.saved_arrays[usize::from(slot)] = save != 0;
            }
            b"DS" => {
                let base = reference(operands, 0)?;
                let destination = usize::from(reference(operands, 1)?);
                let alias = self
                    .memory
                    .aliases
                    .get_mut(destination)
                    .ok_or(ErrorKind::Bounds("alias variable"))?;
                let mut definition = alias.unwrap_or_default();
                definition.base = base;
                *alias = Some(definition);
                definition.offset = self.value(operands, 2)?;
                self.memory.aliases[destination] = Some(definition);
                definition.array = self.value(operands, 3)?;
                if usize::from(definition.array) >= self.memory.arrays.len() {
                    return Err(ErrorKind::Bounds("array slot"));
                }
                self.memory.aliases[destination] = Some(definition);
            }
            b"DR" => {
                *self
                    .memory
                    .aliases
                    .get_mut(usize::from(reference(operands, 0)?))
                    .ok_or(ErrorKind::Bounds("alias variable"))? = None;
            }
            b"DF" => {
                let count = self.value(operands, 1)?;
                let value = self.value(operands, 2)?;
                self.memory.fill(reference(operands, 0)?, count, value)?;
            }
            b"MS" => {
                let slot = self.value(operands, 0)?;
                let Some(Operand::String(bytes)) = operands.get(1) else {
                    return Err(ErrorKind::Operand);
                };
                self.memory.set_string(slot, bytes)?;
            }
            b"MM" => {
                self.memory
                    .copy_string(self.value(operands, 0)?, self.value(operands, 1)?)?;
            }
            b"H" => {
                let width = usize::from(self.value(operands, 0)?);
                let value = self.value(operands, 1)?;
                let mut digits = [b' '; 255];
                let mut number = [0u8; 5];
                let mut remainder = value;
                let mut count = 0;
                loop {
                    count += 1;
                    number[5 - count] = b'0' + (remainder % 10) as u8;
                    remainder /= 10;
                    if remainder == 0 {
                        break;
                    }
                }
                let length = if width == 0 { count } else { width };
                let copied = count.min(length);
                digits[length - copied..length].copy_from_slice(&number[5 - copied..]);
                let location = self.trace.ok_or(ErrorKind::InvalidInstruction)?.location;
                for &digit in &digits[..length] {
                    let bytes = if digit == b' ' {
                        [0x81, 0x40]
                    } else {
                        [0x82, 0x4f + digit - b'0']
                    };
                    self.text.append(location, &bytes)?;
                }
            }
            b"X" => {
                let bytes = self.memory.string(self.value(operands, 0)?)?;
                let end = bytes
                    .iter()
                    .position(|&byte| byte == 0)
                    .unwrap_or(bytes.len());
                self.text.append(
                    self.trace.ok_or(ErrorKind::InvalidInstruction)?.location,
                    &bytes[..end],
                )?;
            }
            b"T" => {
                self.text.x = self.value(operands, 0)?;
                self.text.y = self.value(operands, 1)?;
            }
            b"QD" | b"LD" | b"QC" | b"LP" | b"QP" | b"LT" | b"QT" => {
                return self.save_command(host, opcode, operands);
            }
            b"QB" => {
                self.value(operands, 0)?;
                self.value(operands, 1)?;
                reference(operands, 2)?;
                self.value(operands, 3)?;
            }
            b"NB" => {
                let count = usize::from(self.value(operands, 2)?);
                let source = self.memory.words(reference(operands, 1)?, count)?;
                let mut words = Vec::new();
                words
                    .try_reserve_exact(count)
                    .map_err(|_| ErrorKind::Allocation("NB copy"))?;
                words.extend_from_slice(source);
                self.memory.write_words(reference(operands, 0)?, &words)?;
            }
            b"#" => {
                let index = self.value(operands, 1)?;
                if index == 0 {
                    return Err(ErrorKind::Bounds("zero data table index"));
                }
                let offset = target(operands, 0)?
                    .checked_add(4 * u32::from(index - 1))
                    .ok_or(ErrorKind::Bounds("data table"))?;
                let bytes = page.data(offset, 4).map_err(ErrorKind::Decode)?;
                self.data = Some(Location {
                    page: self.page,
                    offset: u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
                });
            }
            b"F\x03" => {
                let data = self
                    .data
                    .filter(|data| data.page == self.page)
                    .ok_or(ErrorKind::Bounds("F3 data page is not loaded"))?;
                let offset = data
                    .offset
                    .checked_add(2 * u32::from(self.value(operands, 1)?))
                    .ok_or(ErrorKind::Bounds("F3 data offset"))?;
                let bytes = page.data(offset, 2).map_err(ErrorKind::Decode)?;
                self.memory.write(
                    reference(operands, 0)?,
                    u16::from_le_bytes([bytes[0], bytes[1]]),
                )?;
            }
            b"ZT\x01" => {
                self.timer_start = host
                    .ticks()
                    .wrapping_sub(u32::from(self.value(operands, 0)?));
                return Ok(true);
            }
            [b'Z', b'T', mode @ 2..=5] => {
                let elapsed = host.ticks().wrapping_sub(self.timer_start);
                let value = match mode {
                    2 => elapsed / 100,
                    3 => elapsed.wrapping_mul(3) / 100,
                    4 => elapsed.wrapping_mul(3) / 50,
                    _ => elapsed / 10,
                };
                let location = self.trace.ok_or(ErrorKind::InvalidInstruction)?.location;
                self.memory
                    .write(reference(operands, 0)?, host.timer(location, value as u16))?;
                return Ok(true);
            }
            b"Y" => {
                let operation = self.value(operands, 0)?;
                let value = self.value(operands, 1)?;
                match operation {
                    1 => {
                        self.text.clear();
                        host.command(opcode, &[operation, value], None);
                        return self.graphic(host, opcode, &[operation, value], None);
                    }
                    3 if value == 10000 || value == 10001 => {
                        host.command(opcode, &[operation, value], None);
                        host.wait(value)?;
                    }
                    3 => {
                        let input = host.wait(value)?;
                        self.audio.waited(host)?;
                        self.memory.write(0, input)?;
                    }
                    4 => self.memory.write(0, host.random(value))?,
                    _ => return Err(ErrorKind::Unimplemented(opcode)),
                }
                return Ok(true);
            }
            b"R" => {
                if self.text.newline() {
                    host.text_cleared()?;
                }
            }
            b"A" => {
                self.text.clear();
                host.command(opcode, &[], None);
                return self.graphic(host, opcode, &[], None);
            }
            b"SS" | b"SP" | b"SQ" | b"SR" | b"SW" | b"SM" | b"SL" | b"SC" | b"SA" | b"SF"
            | b"SI" | b"SO" | b"ST" | b"SU" | b"SV" | b"MV" => {
                return self.audio_command(host, opcode, operands);
            }
            b"MT" | b"WW" | b"WV" | b"CC" | b"CF" | b"CS" | b"J\0" | b"G\0" | b"PC" | b"CB"
            | b"CD" | b"CE" | b"CL" | b"CM" | b"CP" | b"EC" | b"EE" | b"EG" | b"ES" | b"PF\0"
            | b"PF\x01" | b"PF\x02" | b"PF\x03" | b"PW\0" | b"PW\x01" | b"PW\x02" | b"PW\x03"
            | b"J\x01" | b"J\x02" | b"J\x03" | b"J\x04" | b"G\x01" | b"ZG" | b"ZC" | b"ZM"
            | b"ZS" | b"ZE" | b"ZF" | b"ZD\0" | b"ZD\x01" | b"B\x01" | b"B\x02" | b"B\x03"
            | b"B\x04" | b"ZL" | b"ZH" | b"ZW" | b"ZB" => {
                let mut values = [0; 16];
                let mut count = 0;
                let mut text = None;
                for (index, operand) in operands.iter().enumerate() {
                    if let Operand::String(bytes) = operand {
                        text = Some(*bytes);
                        continue;
                    }
                    let value = if let Operand::Variable(variable) = operand {
                        variable.index
                    } else {
                        self.value(operands, index)?
                    };
                    *values.get_mut(count).ok_or(ErrorKind::Operand)? = value;
                    count += 1;
                }
                match opcode.bytes() {
                    b"B\x03" => self
                        .text
                        .define(values[0], values[1], values[2], values[3], values[4])?,
                    b"B\x04" if values[5] == 0 => self.text.select(values[0])?,
                    b"WV" => self
                        .text
                        .viewport(values[0], values[1], values[2], values[3]),
                    b"ZM" => self.text.font = values[0],
                    b"ZL" => self.text.line_spacing = values[0],
                    b"ZG" => self.image_counter = Some(values[0]),
                    _ => {}
                }
                host.command(opcode, &values[..count], text);
                self.save_graphics_command(opcode, &values[..count]);
                if opcode.bytes() == b"MT"
                    && let Some(bytes) = text
                {
                    let count = (bytes.len() + 13).min(32);
                    for (out, &byte) in self
                        .save_title
                        .iter_mut()
                        .zip(bytes.iter().chain(b" - System 3.5"))
                    {
                        *out = byte;
                    }
                    if count < 32 {
                        self.save_title[count] = 0;
                    }
                }
                return self.graphic(host, opcode, &values[..count], text);
            }
            _ => return Err(ErrorKind::Unimplemented(opcode)),
        }
        Ok(false)
    }

    fn graphic(
        &mut self,
        host: &mut impl Host,
        opcode: Opcode,
        values: &[u16],
        text: Option<&[u8]>,
    ) -> Result<bool, ErrorKind> {
        let result = host.graphics(opcode, values, text)?;
        if let (Some(reference), GraphicResult::ImageLoaded(id)) = (self.image_counter, result) {
            self.memory.increment_base(reference, id)?;
        }
        // PF/PW 0..3 (0x41CFCB) and CE (0x41C018) store the helper's word in
        // v0 whether or not anything is drawn; the uninterrupted result is 0.
        let returned = match result {
            GraphicResult::Value(value) => Some(value),
            _ if matches!(opcode.bytes(), [b'P', b'F' | b'W', 0..=3] | b"CE") => Some(0),
            _ => None,
        };
        if let Some(value) = returned {
            self.memory.write(0, value)?;
        }
        Ok(result == GraphicResult::Stub)
    }
}

fn reference(operands: &[Operand<'_>], index: usize) -> Result<u16, ErrorKind> {
    match operands.get(index) {
        Some(Operand::Variable(variable)) => Ok(variable.index),
        _ => Err(ErrorKind::Operand),
    }
}

fn target(operands: &[Operand<'_>], index: usize) -> Result<u32, ErrorKind> {
    match operands.get(index) {
        Some(Operand::Target(target)) => Ok(*target),
        _ => Err(ErrorKind::Operand),
    }
}

#[cfg(test)]
mod image_binding_tests {
    use super::*;
    #[test]
    fn zg_retains_the_full_word_and_reports_bounds_on_a_later_successful_load() {
        struct Images;
        impl Host for Images {
            fn command(&mut self, _: Opcode, _: &[u16], _: Option<&[u8]>) {}
            fn ticks(&self) -> u32 {
                0
            }
            fn advance(&mut self, _: u32) {}
            fn random(&mut self, _: u16) -> u16 {
                1
            }
            fn graphics(
                &mut self,
                op: Opcode,
                _: &[u16],
                _: Option<&[u8]>,
            ) -> Result<GraphicResult, ErrorKind> {
                Ok(if op.bytes() == b"G\0" {
                    GraphicResult::ImageLoaded(1)
                } else {
                    GraphicResult::Done
                })
            }
        }
        let body = b"ZG\x80\x7fG\0\x41\x7fZZ\0";
        let mut bytes = b"S350".to_vec();
        bytes.extend(32u32.to_le_bytes());
        bytes.extend((32 + body.len() as u32).to_le_bytes());
        bytes.resize(32, 0);
        bytes.extend(body);
        let page = ExecutablePage::decode(&bytes).unwrap();
        let instruction = page.instruction(32, false, |_| Some(0)).unwrap();
        let InstructionKind::Command { opcode, .. } = instruction.kind else {
            panic!("ZG");
        };
        let mut vm = Vm::new(10).unwrap();
        // The internal command boundary accepts the native word even when it
        // cannot address the bounded host bank. It is not a disable sentinel.
        vm.execute(
            &page,
            &mut Images,
            opcode,
            &[Operand::Variable(crate::sco::Variable {
                index: u16::MAX,
                wide: true,
                high_bit: true,
                suffix: None,
            })],
        )
        .unwrap();
        let InstructionKind::Command { opcode, .. } =
            page.instruction(36, false, |_| Some(0)).unwrap().kind
        else {
            panic!("G");
        };
        assert_eq!(
            vm.graphic(&mut Images, opcode, &[1], None),
            Err(ErrorKind::Bounds("image counter reference"))
        );
    }
}
