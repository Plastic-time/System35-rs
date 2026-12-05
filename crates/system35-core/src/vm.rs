//! Incremental execution of decoded S350 pages. See `docs/formats/vm.md`.

mod memory;

use std::fmt;

use crate::sco::{self, InstructionKind, Opcode, Operand, Page};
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
    Allocation(&'static str),
    Stack(&'static str),
    StepLimit(u64),
    Unimplemented(Opcode),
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
            ErrorKind::Allocation(field) => write!(f, "cannot allocate {field}"),
            ErrorKind::Stack(reason) => write!(f, "invalid call stack: {reason}"),
            ErrorKind::StepLimit(limit) => write!(f, "{limit} steps without a message or choice"),
            ErrorKind::Unimplemented(opcode) => write!(f, "unimplemented command {opcode}"),
        }
    }
}

impl std::error::Error for Error {}

/// Platform effects and environmental values are supplied by the caller.
pub trait Host {
    fn command(&mut self, opcode: Opcode, values: &[u16], text: Option<&[u8]>);
    fn ticks(&self) -> u32;
    fn advance(&mut self, milliseconds: u32);
    fn random(&mut self, upper: u16) -> u16;
}

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Continue,
    /// Bytes retain the scenario's encoding, including compact kana.
    Message {
        location: Location,
        bytes: Vec<u8>,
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

struct Frame {
    location: Location,
    page_call: bool,
}

pub struct Vm {
    page: u32,
    offset: Option<u32>,
    memory: Memory,
    stack: Vec<Frame>,
    stack_bytes: usize,
    data: Option<Location>,
    timer_start: u32,
    steps_without_message: u64,
    step_limit: u64,
    coverage: Coverage,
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
            stack: Vec::new(),
            stack_bytes: 0,
            data: None,
            timer_start: 0,
            steps_without_message: 0,
            step_limit,
            coverage: Coverage::default(),
        })
    }

    pub fn page(&self) -> u32 {
        self.page
    }
    pub fn offset(&self) -> Option<u32> {
        self.offset
    }
    pub fn coverage(&self) -> &Coverage {
        &self.coverage
    }

    pub fn variable(&self, index: u16) -> Result<u16, ErrorKind> {
        self.memory.read(index)
    }

    pub fn step(&mut self, page: &Page<'_>, host: &mut impl Host) -> Result<Event, Error> {
        let location = Location {
            page: self.page,
            offset: self.offset.unwrap_or(page.header.header_size),
        };
        self.step_inner(page, host, location)
            .map_err(|kind| Error { location, kind })
    }

    fn step_inner(
        &mut self,
        page: &Page<'_>,
        host: &mut impl Host,
        location: Location,
    ) -> Result<Event, ErrorKind> {
        if page.header.page_id != self.page {
            return Err(ErrorKind::WrongPage(page.header.page_id));
        }
        if self.steps_without_message >= self.step_limit {
            return Err(ErrorKind::StepLimit(self.step_limit));
        }
        let instruction = page
            .instructions
            .at_offset(location.offset)
            .map_err(ErrorKind::Decode)?
            .ok_or(ErrorKind::InvalidInstruction)?;
        self.steps_without_message += 1;
        self.coverage.instructions += 1;
        host.advance(1);
        self.offset = Some(location.offset + instruction.raw.len() as u32);
        match instruction.kind {
            InstructionKind::Message {
                bytes,
                choice: false,
            } => {
                let mut message = Vec::new();
                let mut fragment = bytes;
                loop {
                    if message.len() + fragment.len() > 255 {
                        return Err(ErrorKind::Bounds("native message buffer"));
                    }
                    message
                        .try_reserve_exact(fragment.len())
                        .map_err(|_| ErrorKind::Allocation("message"))?;
                    message.extend_from_slice(fragment);
                    let next = page
                        .instructions
                        .at_offset(self.offset.ok_or(ErrorKind::InvalidInstruction)?)
                        .map_err(ErrorKind::Decode)?;
                    if let Some(next) = next
                        && let InstructionKind::Message {
                            bytes,
                            choice: false,
                        } = next.kind
                    {
                        self.offset = Some(next.offset + next.raw.len() as u32);
                        fragment = bytes;
                        continue;
                    }
                    break;
                }
                self.steps_without_message = 0;
                Ok(Event::Message {
                    location,
                    bytes: message,
                })
            }
            InstructionKind::Command { opcode, operands } => {
                let index = self.coverage.record(opcode)?;
                if opcode.bytes() == b"ZZ\0" {
                    return Ok(Event::Halt);
                }
                match self.execute(page, host, opcode, &operands) {
                    Ok(stubbed) => {
                        self.coverage.commands[index].stubbed += u64::from(stubbed);
                        Ok(Event::Continue)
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
        self.stack.push(Frame {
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
        let frame = self.stack.last().ok_or(ErrorKind::Stack("empty return"))?;
        if frame.page_call != page_call {
            return Err(ErrorKind::Stack("return marker mismatch"));
        }
        self.page = frame.location.page;
        self.offset = Some(frame.location.offset);
        self.stack.pop();
        self.stack_bytes -= if page_call { 13 } else { 7 };
        Ok(())
    }

    fn execute(
        &mut self,
        page: &Page<'_>,
        host: &mut impl Host,
        opcode: Opcode,
        operands: &[Operand<'_>],
    ) -> Result<bool, ErrorKind> {
        match opcode.bytes() {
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
                self.value(operands, 2)?;
                self.memory.allocate(slot, count)?;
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
                self.memory.write(reference(operands, 0)?, value as u16)?;
                return Ok(true);
            }
            b"Y" => {
                let operation = self.value(operands, 0)?;
                let value = self.value(operands, 1)?;
                match operation {
                    1 => host.command(opcode, &[operation, value], None),
                    3 if value == 10000 || value == 10001 => {
                        host.command(opcode, &[operation, value], None)
                    }
                    3 => {
                        host.advance(1000 * u32::from(value) / 60);
                        self.memory.write(0, 0)?;
                    }
                    4 => self.memory.write(0, host.random(value))?,
                    _ => return Err(ErrorKind::Unimplemented(opcode)),
                }
                return Ok(true);
            }
            b"R" => {}
            b"MT" | b"MV" | b"WW" | b"WV" | b"CC" | b"CF" | b"CS" | b"J\0" | b"G\0" | b"PC"
            | b"SP" | b"ZG" | b"ZC" | b"ZM" | b"ZS" | b"ZE" | b"ZD\0" | b"ZD\x01" | b"B\x01"
            | b"B\x02" | b"B\x03" | b"B\x04" => {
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
                host.command(opcode, &values[..count], text);
                return Ok(true);
            }
            _ => return Err(ErrorKind::Unimplemented(opcode)),
        }
        Ok(false)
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
