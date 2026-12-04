//! System 3.5 scenario pages. Text remains in the engine's byte encoding.

mod expression;
mod opcodes;

use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, Write};

pub use expression::{BinaryOp, Expression, IntegerEncoding, Token, VariableEncoding};
pub use opcodes::{OPCODE_SPECS, OpcodeSpec};

/// Maximum number of pending operands in a postfix CALI expression.
pub const MAX_EXPRESSION_DEPTH: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorKind {
    UnsupportedMagic([u8; 4]),
    Truncated(&'static str),
    InvalidHeader(&'static str),
    UnknownOpcode(Vec<u8>),
    InvalidOperand(&'static str),
    UnterminatedString,
    UnterminatedMessage,
    ExpressionDepth,
    ExpressionStack,
    InvalidTarget(u32),
    ConflictingTarget(u32),
    InvalidModel(&'static str),
    EncodedSizeMismatch { expected: u32, actual: usize },
    AllocationFailed(&'static str),
    WriteFailed(io::ErrorKind),
}

/// An error always identifies the byte offset and, when available, the page ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub page: Option<u32>,
    pub offset: usize,
    pub kind: ErrorKind,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(page) = self.page {
            write!(f, "SCO page {page} at 0x{:08x}: ", self.offset)?;
        } else {
            write!(f, "SCO at 0x{:08x}: ", self.offset)?;
        }
        match &self.kind {
            ErrorKind::UnsupportedMagic(magic) => {
                write!(f, "unsupported magic {}", magic.escape_ascii())
            }
            ErrorKind::Truncated(what) => write!(f, "truncated {what}"),
            ErrorKind::InvalidHeader(what) => write!(f, "invalid header: {what}"),
            ErrorKind::UnknownOpcode(bytes) => write!(f, "unknown opcode {:02x?}", bytes),
            ErrorKind::InvalidOperand(what) => write!(f, "invalid operand: {what}"),
            ErrorKind::UnterminatedString => f.write_str("unterminated string"),
            ErrorKind::UnterminatedMessage => f.write_str("unterminated message"),
            ErrorKind::ExpressionDepth => f.write_str("expression nesting limit exceeded"),
            ErrorKind::ExpressionStack => f.write_str("invalid CALI expression stack"),
            ErrorKind::InvalidTarget(target) => {
                write!(f, "target 0x{target:08x} outside page body")
            }
            ErrorKind::ConflictingTarget(target) => {
                write!(
                    f,
                    "target 0x{target:08x} inside an instruction or data table"
                )
            }
            ErrorKind::InvalidModel(reason) => write!(f, "model cannot be encoded: {reason}"),
            ErrorKind::EncodedSizeMismatch { expected, actual } => write!(
                f,
                "encoded length {actual} differs from file size {expected}"
            ),
            ErrorKind::AllocationFailed(what) => write!(f, "cannot allocate {what}"),
            ErrorKind::WriteFailed(kind) => write!(f, "cannot write encoded page: {kind}"),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header<'a> {
    pub magic: [u8; 4],
    pub header_size: u32,
    pub file_size: u32,
    pub page_id: u32,
    pub name: &'a [u8],
    pub padding: &'a [u8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Opcode {
    bytes: [u8; 3],
    length: u8,
}

impl Opcode {
    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..usize::from(self.length)]
    }
}

impl fmt::Display for Opcode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for &byte in self.bytes() {
            if byte.is_ascii_graphic() {
                write!(f, "{}", char::from(byte))?;
            } else {
                write!(f, "\\x{byte:02x}")?;
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operand<'a> {
    Byte(u8),
    Target(u32),
    Expression(Expression),
    Variable(Variable),
    /// A colon-terminated command string, without the colon.
    String(&'a [u8]),
}

/// Native reference operands retain their width, high bit and unchecked suffix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Variable {
    pub index: u16,
    pub wide: bool,
    pub high_bit: bool,
    pub suffix: Option<u8>,
}

impl Variable {
    fn read(c: &mut Cursor<'_>, terminated: bool) -> Result<Self, Error> {
        let byte = c.byte()?;
        let wide = byte & 0x40 != 0;
        let index = if wide {
            (u16::from(byte & 0x3f) << 8) | u16::from(c.byte()?)
        } else {
            u16::from(byte & 0x3f)
        };
        let suffix = if terminated { Some(c.byte()?) } else { None };
        Ok(Self {
            index,
            wide,
            high_bit: byte & 0x80 != 0,
            suffix,
        })
    }

    fn write_to(self, out: &mut impl Write) -> io::Result<()> {
        if (self.wide && self.index > 0x3fff) || (!self.wide && self.index > 0x3f) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "variable encoding width",
            ));
        }
        let high_bit = if self.high_bit { 0x80 } else { 0 };
        if self.wide {
            out.write_all(&[(self.index >> 8) as u8 | 0x40 | high_bit, self.index as u8])?;
        } else {
            out.write_all(&[self.index as u8 | high_bit])?;
        }
        if let Some(byte) = self.suffix {
            out.write_all(&[byte])?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstructionKind<'a> {
    Command {
        opcode: Opcode,
        operands: Vec<Operand<'a>>,
    },
    Message {
        bytes: &'a [u8],
        choice: bool,
    },
    Data {
        bytes: &'a [u8],
    },
    DataTable {
        targets: Vec<u32>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instruction<'a> {
    pub offset: u32,
    pub kind: InstructionKind<'a>,
    /// The input bytes are retained for inspection, independently of the encoder.
    pub raw: &'a [u8],
    /// Encoded bytes that the native handler does not read (observed ZZ0 only).
    pub unread: &'a [u8],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page<'a> {
    pub header: Header<'a>,
    pub instructions: Vec<Instruction<'a>>,
}

struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
    page: Option<u32>,
}

impl<'a> Cursor<'a> {
    fn error(&self, offset: usize, kind: ErrorKind) -> Error {
        Error {
            page: self.page,
            offset,
            kind,
        }
    }

    fn take(&mut self, length: usize, what: &'static str) -> Result<&'a [u8], Error> {
        let end = self
            .pos
            .checked_add(length)
            .filter(|&end| end <= self.bytes.len())
            .ok_or_else(|| self.error(self.pos, ErrorKind::Truncated(what)))?;
        let value = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(value)
    }

    fn byte(&mut self) -> Result<u8, Error> {
        Ok(self.take(1, "operand")?[0])
    }

    fn word(&mut self) -> Result<u16, Error> {
        let b = self.take(2, "word operand")?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn dword(&mut self) -> Result<u32, Error> {
        let b = self.take(4, "address operand")?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn command_string(&mut self) -> Result<&'a [u8], Error> {
        let start = self.pos;
        while self.pos < self.bytes.len() {
            let byte = self.byte()?;
            if byte == b':' {
                return Ok(&self.bytes[start..self.pos - 1]);
            }
            if is_lead(byte) {
                self.byte()?;
            }
        }
        Err(self.error(start, ErrorKind::UnterminatedString))
    }
}

impl<'a> Page<'a> {
    pub fn decode(bytes: &'a [u8]) -> Result<Self, Error> {
        let mut c = Cursor {
            bytes,
            pos: 0,
            page: None,
        };
        let m = c.take(4, "magic")?;
        let magic = [m[0], m[1], m[2], m[3]];
        if &magic != b"S350" {
            return Err(c.error(0, ErrorKind::UnsupportedMagic(magic)));
        }
        let header_size = c.dword()?;
        let file_size = c.dword()?;
        let page_id = c.dword()?;
        c.page = Some(page_id);
        if file_size as u64 != bytes.len() as u64 {
            return Err(c.error(
                8,
                ErrorKind::InvalidHeader("file size does not match input"),
            ));
        }
        if header_size != 32 {
            return Err(c.error(4, ErrorKind::InvalidHeader("unobserved S350 header size")));
        }
        let name_length = usize::from(c.word()?);
        if name_length > header_size as usize - c.pos {
            return Err(c.error(16, ErrorKind::InvalidHeader("name exceeds header")));
        }
        let name = c.take(name_length, "source name")?;
        let padding = c.take(header_size as usize - c.pos, "header padding")?;
        let header = Header {
            magic,
            header_size,
            file_size,
            page_id,
            name,
            padding,
        };
        let instructions = decode_body(&mut c, header_size as usize)?;
        Ok(Self {
            header,
            instructions,
        })
    }

    /// Serialize fields and decoded operands, preserving their original encodings.
    pub fn write_to(&self, out: &mut impl Write) -> Result<(), Error> {
        let bytes = self.encode()?;
        out.write_all(&bytes)
            .map_err(|error| self.encoding_error(0, ErrorKind::WriteFailed(error.kind())))
    }

    fn write_fields(&self, out: &mut impl Write) -> io::Result<()> {
        out.write_all(&self.header.magic)?;
        out.write_all(&self.header.header_size.to_le_bytes())?;
        out.write_all(&self.header.file_size.to_le_bytes())?;
        out.write_all(&self.header.page_id.to_le_bytes())?;
        let name_length = u16::try_from(self.header.name.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "SCO name is too long"))?;
        out.write_all(&name_length.to_le_bytes())?;
        out.write_all(self.header.name)?;
        out.write_all(self.header.padding)?;
        for instruction in &self.instructions {
            match &instruction.kind {
                InstructionKind::Command { opcode, operands } => {
                    out.write_all(opcode.bytes())?;
                    for operand in operands {
                        match operand {
                            Operand::Byte(value) => out.write_all(&[*value])?,
                            Operand::Target(value) => out.write_all(&value.to_le_bytes())?,
                            Operand::Expression(expr) => expr.write_to(out)?,
                            Operand::Variable(var) => var.write_to(out)?,
                            Operand::String(bytes) => {
                                out.write_all(bytes)?;
                                out.write_all(b":")?;
                            }
                        }
                    }
                }
                InstructionKind::Message { bytes, .. } | InstructionKind::Data { bytes, .. } => {
                    out.write_all(bytes)?;
                }
                InstructionKind::DataTable { targets } => {
                    for target in targets {
                        out.write_all(&target.to_le_bytes())?;
                    }
                }
            }
            out.write_all(instruction.unread)?;
        }
        Ok(())
    }

    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        // The decoded length is bounded by the page, not an unchecked header count.
        let length = self
            .instructions
            .iter()
            .try_fold(
                18usize + self.header.name.len() + self.header.padding.len(),
                |length, instruction| length.checked_add(instruction.raw.len()),
            )
            .ok_or_else(|| self.encoding_error(0, ErrorKind::InvalidModel("size overflow")))?;
        let mut out = Vec::new();
        out.try_reserve_exact(length)
            .map_err(|_| self.encoding_error(0, ErrorKind::AllocationFailed("encoded page")))?;
        let mut out = FallibleOutput(out);
        self.write_fields(&mut out).map_err(|error| {
            self.encoding_error(
                0,
                if error.kind() == io::ErrorKind::InvalidInput {
                    ErrorKind::InvalidModel("operand encoding")
                } else {
                    ErrorKind::AllocationFailed("encoded page")
                },
            )
        })?;
        let out = out.0;
        if out.len() != self.header.file_size as usize {
            return Err(self.encoding_error(
                8,
                ErrorKind::EncodedSizeMismatch {
                    expected: self.header.file_size,
                    actual: out.len(),
                },
            ));
        }
        let decoded = Page::decode(&out).map_err(|error| {
            self.encoding_error(
                error.offset,
                ErrorKind::InvalidModel("encoded bytes do not decode"),
            )
        })?;
        if self.header != decoded.header || self.instructions.len() != decoded.instructions.len() {
            return Err(
                self.encoding_error(0, ErrorKind::InvalidModel("encoded structure changed"))
            );
        }
        for (model, decoded) in self.instructions.iter().zip(&decoded.instructions) {
            if model.offset != decoded.offset
                || model.kind != decoded.kind
                || model.unread != decoded.unread
            {
                return Err(self.encoding_error(
                    model.offset as usize,
                    ErrorKind::InvalidModel("encoded instruction changed"),
                ));
            }
        }
        Ok(out)
    }

    fn encoding_error(&self, offset: usize, kind: ErrorKind) -> Error {
        Error {
            page: Some(self.header.page_id),
            offset,
            kind,
        }
    }
}

struct FallibleOutput(Vec<u8>);

impl Write for FallibleOutput {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.try_reserve(bytes.len()).map_err(io::Error::other)?;
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn decode_body<'a>(c: &mut Cursor<'a>, header_size: usize) -> Result<Vec<Instruction<'a>>, Error> {
    let mut instructions = Vec::new();
    let mut menu = false;
    let mut marks = BTreeMap::new();
    marks.insert(c.bytes.len(), (Mark::Code, c.bytes.len()));
    while c.pos < c.bytes.len() {
        let start = c.pos;
        let mut unread = &c.bytes[start..start];
        let kind = if marks.get(&start).map(|mark| mark.0) == Some(Mark::Table) {
            let mut targets = Vec::new();
            let mut end = marks
                .range(start + 1..)
                .next()
                .map_or(c.bytes.len(), |(&offset, _)| offset);
            while c.pos < end {
                let at = c.pos;
                if end - c.pos < 4 {
                    return Err(c.error(at, ErrorKind::Truncated("data table")));
                }
                let target = c.dword()?;
                if (target as usize) < c.pos || target as usize >= c.bytes.len() {
                    return Err(c.error(at, ErrorKind::InvalidTarget(target)));
                }
                end = end.min(target as usize);
                targets.push(target);
            }
            for &target in &targets {
                add_mark(c, &mut marks, target as usize, Mark::Data, start)?;
            }
            InstructionKind::DataTable { targets }
        } else if marks.get(&start).map(|mark| mark.0) == Some(Mark::Data) {
            let end = marks
                .range(start + 1..)
                .next()
                .map_or(c.bytes.len(), |(&offset, _)| offset);
            let bytes = c.take(end - start, "data block")?;
            InstructionKind::Data { bytes }
        } else if c.bytes[start] == b' ' || c.bytes[start] >= 0x80 {
            while c.pos < c.bytes.len() && (c.bytes[c.pos] == b' ' || c.bytes[c.pos] >= 0x80) {
                let byte = c.byte()?;
                if is_lead(byte) {
                    c.take(1, "message")
                        .map_err(|_| c.error(start, ErrorKind::UnterminatedMessage))?;
                }
                if marks.get(&c.pos).is_some_and(|mark| mark.0 != Mark::Code) {
                    break;
                }
            }
            if c.pos == c.bytes.len() {
                return Err(c.error(start, ErrorKind::UnterminatedMessage));
            }
            InstructionKind::Message {
                bytes: &c.bytes[start..c.pos],
                choice: menu,
            }
        } else {
            let opcode = opcodes::read(c)?;
            let mut operands = Vec::new();
            match opcode.bytes() {
                b"$" => {
                    menu = !menu;
                    if menu {
                        operands.push(Operand::Target(c.dword()?));
                    }
                }
                b"O" | b"SV" => {
                    let first = expression::read(c)?;
                    let value = first.constant();
                    operands.push(Operand::Expression(first));
                    let reference = value.map(|value| {
                        if opcode.bytes() == b"SV" {
                            value & 4 != 0
                        } else {
                            value != 0
                        }
                    });
                    if reference == Some(false) {
                        operands.push(Operand::Expression(expression::read(c)?));
                    } else {
                        let second = Variable::read(c, true)?;
                        if reference.is_none() && (!second.high_bit || second.suffix != Some(0x7f))
                        {
                            return Err(c.error(
                                start,
                                ErrorKind::InvalidOperand("runtime-dependent operand layout"),
                            ));
                        }
                        operands.push(Operand::Variable(second));
                    }
                }
                b"EE" | b"EG" => {
                    let first = expression::read(c)?;
                    let index = first.constant();
                    operands.push(Operand::Expression(first));
                    match index {
                        Some(0..=20) => {
                            for _ in 0..4 {
                                operands.push(Operand::Expression(expression::read(c)?));
                            }
                        }
                        Some(_) => {}
                        None => {
                            return Err(c.error(
                                start,
                                ErrorKind::InvalidOperand("runtime-dependent operand layout"),
                            ));
                        }
                    }
                }
                _ => {
                    let sig = opcodes::signature(opcode, c)?;
                    for token in sig.split_whitespace() {
                        operands.push(match token {
                            "E" => Operand::Expression(expression::read(c)?),
                            "R" => Operand::Variable(Variable::read(c, true)?),
                            "V" => Operand::Variable(Variable::read(c, false)?),
                            "u8" => Operand::Byte(c.byte()?),
                            "u32" => Operand::Target(c.dword()?),
                            "S:" => Operand::String(c.command_string()?),
                            _ => return Err(c.error(start, ErrorKind::InvalidOperand("signature"))),
                        });
                    }
                }
            }
            for operand in &operands {
                if let Operand::Target(target) = operand {
                    if !(*target == 0 && opcode.bytes() == b"\\")
                        && (*target < header_size as u32 || *target as usize >= c.bytes.len())
                    {
                        return Err(c.error(start, ErrorKind::InvalidTarget(*target)));
                    }
                    if *target != 0 {
                        let mark = if opcode.bytes() == b"#" {
                            Mark::Table
                        } else {
                            Mark::Code
                        };
                        add_mark(c, &mut marks, *target as usize, mark, start)?;
                    }
                }
            }
            if opcode.bytes() == b"}"
                && let Some(Operand::Byte(skip)) = operands.last()
            {
                let target = c.pos.checked_add(usize::from(*skip)).ok_or_else(|| {
                    c.error(
                        start,
                        ErrorKind::InvalidOperand("relative address overflow"),
                    )
                })?;
                if target >= c.bytes.len() {
                    return Err(c.error(
                        start,
                        ErrorKind::InvalidTarget(u32::try_from(target).unwrap_or(u32::MAX)),
                    ));
                }
                add_mark(c, &mut marks, target, Mark::Code, start)?;
            }
            if opcode.bytes() == b"ZZ\0" {
                unread = c.take(2, "unread ZZ0 bytes")?;
                if unread != b"\x40\x7f" {
                    return Err(c.error(
                        start,
                        ErrorKind::InvalidOperand("unobserved unread bytes after ZZ0"),
                    ));
                }
            }
            InstructionKind::Command { opcode, operands }
        };
        instructions.push(Instruction {
            offset: start as u32,
            kind,
            raw: &c.bytes[start..c.pos],
            unread,
        });
    }
    // A later jump may reveal a label in an earlier message run.
    let instructions = split_messages(c, instructions, &marks);
    for (&target, (mark, source)) in &marks {
        if target == c.bytes.len() {
            continue;
        }
        let found = instructions
            .binary_search_by_key(&(target as u32), |instruction| instruction.offset)
            .ok()
            .map(|index| &instructions[index].kind);
        let valid = matches!(
            (mark, found),
            (
                Mark::Code,
                Some(InstructionKind::Command { .. } | InstructionKind::Message { .. })
            ) | (Mark::Table, Some(InstructionKind::DataTable { .. }))
                | (Mark::Data, Some(InstructionKind::Data { .. }))
        );
        if !valid {
            return Err(c.error(*source, ErrorKind::ConflictingTarget(target as u32)));
        }
    }
    Ok(instructions)
}

fn split_messages<'a>(
    c: &Cursor<'a>,
    instructions: Vec<Instruction<'a>>,
    marks: &BTreeMap<usize, (Mark, usize)>,
) -> Vec<Instruction<'a>> {
    let mut result = Vec::with_capacity(instructions.len());
    for instruction in instructions {
        if let InstructionKind::Message { bytes, choice } = instruction.kind {
            let mut start = instruction.offset as usize;
            let end = start + bytes.len();
            let mut position = start;
            while position < end {
                if position != start && marks.get(&position).map(|mark| mark.0) == Some(Mark::Code)
                {
                    let bytes = &c.bytes[start..position];
                    result.push(Instruction {
                        offset: start as u32,
                        kind: InstructionKind::Message { bytes, choice },
                        raw: bytes,
                        unread: &[],
                    });
                    start = position;
                }
                position += if is_lead(c.bytes[position]) { 2 } else { 1 };
            }
            let bytes = &c.bytes[start..end];
            result.push(Instruction {
                offset: start as u32,
                kind: InstructionKind::Message { bytes, choice },
                raw: bytes,
                unread: &[],
            });
        } else {
            result.push(instruction);
        }
    }
    result
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    Code,
    Table,
    Data,
}

fn add_mark(
    c: &Cursor<'_>,
    marks: &mut BTreeMap<usize, (Mark, usize)>,
    offset: usize,
    mark: Mark,
    source: usize,
) -> Result<(), Error> {
    if marks.get(&offset).is_some_and(|old| old.0 != mark) {
        return Err(c.error(source, ErrorKind::ConflictingTarget(offset as u32)));
    }
    marks.insert(offset, (mark, source));
    Ok(())
}

fn is_lead(byte: u8) -> bool {
    matches!(byte, 0x80..=0x9f | 0xe0..=0xff)
}

/// Expand the scenario's compact kana bytes before applying a display code page.
pub fn expand_message(bytes: &[u8]) -> Vec<u8> {
    const KANA: [u16; 63] = [
        0x8140, 0x8142, 0x8175, 0x8176, 0x8141, 0x8145, 0x82f0, 0x829f, 0x82a1, 0x82a3, 0x82a5,
        0x82a7, 0x82e1, 0x82e3, 0x82e5, 0x82c1, 0x815b, 0x82a0, 0x82a2, 0x82a4, 0x82a6, 0x82a8,
        0x82a9, 0x82ab, 0x82ad, 0x82af, 0x82b1, 0x82b3, 0x82b5, 0x82b7, 0x82b9, 0x82bb, 0x82bd,
        0x82bf, 0x82c2, 0x82c4, 0x82c6, 0x82c8, 0x82c9, 0x82ca, 0x82cb, 0x82cc, 0x82cd, 0x82d0,
        0x82d3, 0x82d6, 0x82d9, 0x82dc, 0x82dd, 0x82de, 0x82df, 0x82e0, 0x82e2, 0x82e4, 0x82e6,
        0x82e7, 0x82e8, 0x82e9, 0x82ea, 0x82eb, 0x82ed, 0x82f1, 0x814a,
    ];
    let mut out = Vec::with_capacity(bytes.len().saturating_mul(2));
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if is_lead(byte) && i + 1 < bytes.len() {
            out.extend_from_slice(&bytes[i..i + 2]);
            i += 2;
        } else {
            if byte == b' ' || matches!(byte, 0xa0..=0xdf) {
                let index = if matches!(byte, 0xa0..=0xdd) {
                    usize::from(byte - 0xa0)
                } else {
                    0
                };
                out.extend_from_slice(&KANA[index].to_be_bytes());
            } else {
                out.push(byte);
            }
            i += 1;
        }
    }
    out
}
