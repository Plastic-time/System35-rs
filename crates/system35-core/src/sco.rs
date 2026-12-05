//! System 3.5 scenario pages. Text remains in the engine's byte encoding.

mod expression;
mod opcodes;
mod storage;

use std::fmt;
use std::io::{self, Write};

pub use expression::{BinaryOp, Expression, IntegerEncoding, Token, VariableEncoding};
pub use opcodes::{OPCODE_SPECS, OpcodeSpec};
use storage::Instruction;
use storage::{CHOICE, COMMAND, DATA, MESSAGE, TABLE};
pub use storage::{InstructionModel, Instructions};

/// A decoded field whose value does not fit its retained encoding.
#[derive(Debug)]
struct Unencodable(&'static str);

impl fmt::Display for Unencodable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} does not fit its encoding", self.0)
    }
}

impl std::error::Error for Unencodable {}

fn unencodable(field: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, Unencodable(field))
}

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

impl<'a> Header<'a> {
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
        Ok(Self {
            magic,
            header_size,
            file_size,
            page_id,
            name,
            padding,
        })
    }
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

    /// True when no listed signature matches and the operands follow the
    /// native handler's default branch for this command family.
    pub fn is_native_default(&self) -> bool {
        !OPCODE_SPECS.iter().any(|spec| spec.bytes == self.bytes())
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
            return Err(unencodable("variable encoding width"));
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
pub struct Page<'a> {
    pub header: Header<'a>,
    pub instructions: Instructions<'a>,
}

/// A bounded page decoded one instruction at a time using runtime variables.
/// Unlike the static page model, unreachable bytes need not have a fixed layout.
pub struct ExecutablePage<'a> {
    pub header: Header<'a>,
    bytes: &'a [u8],
}

impl<'a> ExecutablePage<'a> {
    pub fn decode(bytes: &'a [u8]) -> Result<Self, Error> {
        Ok(Self {
            header: Header::decode(bytes)?,
            bytes,
        })
    }

    pub fn data(&self, offset: u32, length: usize) -> Result<&'a [u8], Error> {
        body_data(&self.header, self.bytes, offset, length)
    }

    /// The native scanner retains its display buffer before text, H or X.
    pub fn continues_message(&self, offset: u32) -> Result<bool, Error> {
        let byte = self.data(offset, 1)?[0];
        Ok(byte == b' ' || byte >= 0x80 || byte == b'H' || byte == b'X')
    }

    /// Decode at the native cursor. Choice state is supplied by the VM and is
    /// never reset by loading a page. Variable lookup must use runtime values.
    pub fn instruction(
        &self,
        offset: u32,
        choice_open: bool,
        mut variable: impl FnMut(u16) -> Option<u16>,
    ) -> Result<InstructionModel<'a>, Error> {
        self.data(offset, 1)?;
        let start = offset as usize;
        let mut c = Cursor {
            bytes: self.bytes,
            pos: start,
            page: Some(self.header.page_id),
        };
        let mut unread = &self.bytes[start..start];
        let first = self.bytes[start];
        let kind = if first == b' ' || first >= 0x80 {
            while c.pos < self.bytes.len()
                && (self.bytes[c.pos] == b' ' || self.bytes[c.pos] >= 0x80)
            {
                if is_lead(c.byte()?) {
                    c.take(1, "message")
                        .map_err(|_| c.error(start, ErrorKind::UnterminatedMessage))?;
                }
            }
            if c.pos == self.bytes.len() {
                return Err(c.error(start, ErrorKind::UnterminatedMessage));
            }
            InstructionKind::Message {
                bytes: &self.bytes[start..c.pos],
                choice: choice_open,
            }
        } else {
            read_command(
                &mut c,
                &mut { choice_open },
                &mut unread,
                Some(&mut variable),
            )?
        };
        Ok(InstructionModel {
            offset,
            kind,
            raw: &self.bytes[start..c.pos],
            unread,
        })
    }
}

fn body_data<'a>(
    header: &Header<'_>,
    bytes: &'a [u8],
    offset: u32,
    length: usize,
) -> Result<&'a [u8], Error> {
    let start = offset as usize;
    let error = || Error {
        page: Some(header.page_id),
        offset: start,
        kind: ErrorKind::InvalidTarget(offset),
    };
    if start < header.header_size as usize {
        return Err(error());
    }
    start
        .checked_add(length)
        .and_then(|end| bytes.get(start..end))
        .ok_or_else(error)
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
                if self.pos == self.bytes.len() {
                    break;
                }
                self.pos += 1;
            }
        }
        Err(self.error(start, ErrorKind::UnterminatedString))
    }
}

impl<'a> Page<'a> {
    /// Read a bounded body span for commands that address scenario data.
    pub fn data(&self, offset: u32, length: usize) -> Result<&'a [u8], Error> {
        body_data(&self.header, self.instructions.source, offset, length)
    }

    pub fn decode(bytes: &'a [u8]) -> Result<Self, Error> {
        let header = Header::decode(bytes)?;
        let mut c = Cursor {
            bytes,
            pos: header.header_size as usize,
            page: Some(header.page_id),
        };
        let instructions = decode_body(&mut c, header.header_size as usize)?;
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

    fn write_fields(&self, out: &mut impl Write) -> Result<(), Error> {
        let map_error = |offset: usize, error: io::Error| {
            self.encoding_error(
                offset,
                if error.kind() == io::ErrorKind::InvalidInput {
                    ErrorKind::InvalidModel(
                        error
                            .get_ref()
                            .and_then(|inner| inner.downcast_ref::<Unencodable>())
                            .map_or("operand encoding", |field| field.0),
                    )
                } else {
                    ErrorKind::AllocationFailed("encoded page")
                },
            )
        };
        (|| -> io::Result<()> {
            out.write_all(&self.header.magic)?;
            out.write_all(&self.header.header_size.to_le_bytes())?;
            out.write_all(&self.header.file_size.to_le_bytes())?;
            out.write_all(&self.header.page_id.to_le_bytes())?;
            let name_length = u16::try_from(self.header.name.len())
                .map_err(|_| unencodable("SCO name length"))?;
            out.write_all(&name_length.to_le_bytes())?;
            out.write_all(self.header.name)?;
            out.write_all(self.header.padding)?;
            Ok(())
        })()
        .map_err(|error| map_error(0, error))?;
        for instruction in self.instructions.iter() {
            let instruction = instruction?;
            let offset = instruction.offset as usize;
            (|| -> io::Result<()> {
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
                    InstructionKind::Message { bytes, .. }
                    | InstructionKind::Data { bytes, .. } => {
                        out.write_all(bytes)?;
                    }
                    InstructionKind::DataTable { targets } => {
                        for target in targets {
                            out.write_all(&target.to_le_bytes())?;
                        }
                    }
                }
                out.write_all(instruction.unread)?;
                Ok(())
            })()
            .map_err(|error| map_error(offset, error))?;
        }
        Ok(())
    }

    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        let mut out = Vec::new();
        out.try_reserve_exact(self.instructions.source.len())
            .map_err(|_| self.encoding_error(0, ErrorKind::AllocationFailed("encoded page")))?;
        let mut out = FallibleOutput(out);
        self.write_fields(&mut out)?;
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
                match error.kind {
                    kind @ ErrorKind::AllocationFailed(_) => kind,
                    _ => ErrorKind::InvalidModel("encoded bytes do not decode"),
                },
            )
        })?;
        if self.header != decoded.header || self.instructions.len() != decoded.instructions.len() {
            return Err(
                self.encoding_error(0, ErrorKind::InvalidModel("encoded structure changed"))
            );
        }
        for (model, decoded) in self.instructions.iter().zip(decoded.instructions.iter()) {
            let model = model?;
            let decoded = decoded?;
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

fn read_command<'a>(
    c: &mut Cursor<'a>,
    menu: &mut bool,
    unread: &mut &'a [u8],
    mut variables: Option<&mut dyn FnMut(u16) -> Option<u16>>,
) -> Result<InstructionKind<'a>, Error> {
    let start = c.pos;
    let opcode = opcodes::read(c)?;
    let mut operands = Vec::new();
    match opcode.bytes() {
        b"$" => {
            *menu = !*menu;
            if *menu {
                push_operand(&mut operands, Operand::Target(c.dword()?), c)?;
            }
        }
        b"O" | b"SV" => {
            let first = expression::read(c)?;
            let value = match variables.as_mut() {
                Some(lookup) => first.evaluate(&mut **lookup),
                None => first.constant(),
            };
            if variables.is_some() && value.is_none() {
                return Err(c.error(
                    start,
                    ErrorKind::InvalidOperand("unavailable runtime variable"),
                ));
            }
            push_operand(&mut operands, Operand::Expression(first), c)?;
            let reference = value.map(|value| {
                if opcode.bytes() == b"SV" {
                    value & 4 != 0
                } else {
                    value != 0
                }
            });
            if reference == Some(false) {
                push_operand(&mut operands, Operand::Expression(expression::read(c)?), c)?;
            } else {
                let second = Variable::read(c, true)?;
                if reference.is_none() && (!second.high_bit || second.suffix != Some(0x7f)) {
                    return Err(c.error(
                        start,
                        ErrorKind::InvalidOperand("runtime-dependent operand layout"),
                    ));
                }
                push_operand(&mut operands, Operand::Variable(second), c)?;
            }
        }
        [b'G', mode] if !matches!(*mode, 0 | 1 | b'S') => {
            let first = expression::read(c)?;
            let value = match variables.as_mut() {
                Some(lookup) => first.evaluate(&mut **lookup),
                None => first.constant(),
            };
            push_operand(&mut operands, Operand::Expression(first), c)?;
            match value {
                Some(0) => {
                    push_operand(&mut operands, Operand::Expression(expression::read(c)?), c)?;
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
        b"EE" | b"EG" => {
            let first = expression::read(c)?;
            let index = match variables.as_mut() {
                Some(lookup) => first.evaluate(&mut **lookup),
                None => first.constant(),
            };
            push_operand(&mut operands, Operand::Expression(first), c)?;
            match index {
                Some(0..=20) => {
                    for _ in 0..4 {
                        push_operand(&mut operands, Operand::Expression(expression::read(c)?), c)?;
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
                push_operand(
                    &mut operands,
                    match token {
                        "E" => Operand::Expression(expression::read(c)?),
                        "R" => Operand::Variable(Variable::read(c, true)?),
                        "V" => Operand::Variable(Variable::read(c, false)?),
                        "u8" => Operand::Byte(c.byte()?),
                        "u32" => Operand::Target(c.dword()?),
                        "S:" => Operand::String(c.command_string()?),
                        _ => return Err(c.error(start, ErrorKind::InvalidOperand("signature"))),
                    },
                    c,
                )?;
            }
        }
    }

    if opcode.bytes() == b"ZZ\0" && variables.is_none() {
        *unread = c.take(2, "unread ZZ0 bytes")?;
        if *unread != b"\x40\x7f" {
            return Err(c.error(
                start,
                ErrorKind::InvalidOperand("unobserved unread bytes after ZZ0"),
            ));
        }
    }

    Ok(InstructionKind::Command { opcode, operands })
}

fn decode_body<'a>(c: &mut Cursor<'a>, header_size: usize) -> Result<Instructions<'a>, Error> {
    let mut instructions = Instructions::new(c);
    let mut menu = false;
    let mut marks = Marks::default();
    while c.pos < c.bytes.len() {
        let start = c.pos;
        let incoming_menu = menu;
        let class = if marks.get(start) == Some(Mark::Table) {
            let mut end = marks.next_after(start, c.bytes.len());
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
            }
            let table_end = c.pos;
            let mut at = start;
            while at < table_end {
                let b = &c.bytes[at..at + 4];
                let target = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                marks.insert(c, target as usize, Mark::Data, start)?;
                at += 4;
            }
            TABLE
        } else if marks.get(start) == Some(Mark::Data) {
            let end = marks.next_after(start, c.bytes.len());
            c.take(end - start, "data block")?;
            DATA
        } else if c.bytes[start] == b' ' || c.bytes[start] >= 0x80 {
            while c.pos < c.bytes.len() && (c.bytes[c.pos] == b' ' || c.bytes[c.pos] >= 0x80) {
                let byte = c.byte()?;
                if is_lead(byte) {
                    c.take(1, "message")
                        .map_err(|_| c.error(start, ErrorKind::UnterminatedMessage))?;
                }
                if marks.get(c.pos).is_some_and(|mark| mark != Mark::Code) {
                    break;
                }
            }
            if c.pos == c.bytes.len() {
                return Err(c.error(start, ErrorKind::UnterminatedMessage));
            }
            MESSAGE
        } else {
            let mut unread = &c.bytes[start..start];
            let InstructionKind::Command { opcode, operands } =
                read_command(c, &mut menu, &mut unread, None)?
            else {
                unreachable!()
            };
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
                        marks.insert(c, *target as usize, mark, start)?;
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
                marks.insert(c, target, Mark::Code, start)?;
            }

            COMMAND
        };
        instructions.push(
            Instruction {
                offset: start as u32,
                flags: class | if incoming_menu { CHOICE } else { 0 },
            },
            c,
        )?;
    }
    split_messages(c, &mut instructions, &marks)?;
    // Walk both sorted lists once; many distinct labels do not require a tree.
    let mut record_index = 0;
    for (index, &kind) in marks
        .kinds
        .iter()
        .enumerate()
        .filter(|(_, kind)| **kind != 0)
    {
        let target = index + 32;
        while record_index < instructions.len()
            && (instructions.records[record_index].offset as usize) < target
        {
            record_index += 1;
        }
        let class = instructions
            .records
            .get(record_index)
            .filter(|r| r.offset as usize == target)
            .map(|r| r.class());
        let valid = matches!(
            (kind, class),
            (1, Some(COMMAND | MESSAGE)) | (2, Some(TABLE)) | (3, Some(DATA))
        );
        if !valid {
            return Err(c.error(
                marks.sources[index] as usize,
                ErrorKind::ConflictingTarget(target as u32),
            ));
        }
    }
    Ok(instructions)
}

fn split_messages(
    c: &Cursor<'_>,
    instructions: &mut Instructions<'_>,
    marks: &Marks,
) -> Result<(), Error> {
    if marks.kinds.is_empty() {
        return Ok(());
    }
    let initial_len = instructions.len();
    for index in 0..initial_len {
        let record = instructions.records[index];
        if record.class() != MESSAGE {
            continue;
        }
        let start = record.offset as usize;
        let end = if index + 1 < initial_len {
            instructions.records[index + 1].offset as usize
        } else {
            c.bytes.len()
        };
        let mut fragment = start;
        let mut position = start;
        while position < end {
            if position != start && marks.get(position) == Some(Mark::Code) {
                if fragment != start {
                    instructions.push(
                        Instruction {
                            offset: fragment as u32,
                            flags: record.flags,
                        },
                        c,
                    )?;
                }
                fragment = position;
            }
            position += if is_lead(c.bytes[position]) { 2 } else { 1 };
        }
        if fragment != start {
            instructions.push(
                Instruction {
                    offset: fragment as u32,
                    flags: record.flags,
                },
                c,
            )?;
        }
    }
    if instructions.len() != initial_len {
        instructions.records.sort_unstable_by_key(|r| r.offset);
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Mark {
    Code = 1,
    Table = 2,
    Data = 3,
}

#[derive(Default)]
struct Marks {
    kinds: Vec<u8>,
    sources: Vec<u32>,
}

impl Marks {
    fn get(&self, offset: usize) -> Option<Mark> {
        match offset.checked_sub(32).and_then(|at| self.kinds.get(at)) {
            Some(1) => Some(Mark::Code),
            Some(2) => Some(Mark::Table),
            Some(3) => Some(Mark::Data),
            _ => None,
        }
    }

    fn next_after(&self, offset: usize, end: usize) -> usize {
        if self.kinds.is_empty() {
            return end;
        }
        self.kinds[offset - 32 + 1..]
            .iter()
            .position(|&kind| kind != 0)
            .map_or(end, |at| offset + 1 + at)
    }

    fn insert(
        &mut self,
        c: &Cursor<'_>,
        offset: usize,
        mark: Mark,
        source: usize,
    ) -> Result<(), Error> {
        if self.get(offset).is_some_and(|old| old != mark) {
            return Err(c.error(source, ErrorKind::ConflictingTarget(offset as u32)));
        }
        if self.kinds.is_empty() {
            let length = c.bytes.len() - 32;
            reserve(&mut self.kinds, length, length, c, "target kinds")?;
            self.kinds.resize(length, 0);
            reserve(&mut self.sources, length, length, c, "target sources")?;
            self.sources.resize(length, 0);
        }
        self.kinds[offset - 32] = mark as u8;
        self.sources[offset - 32] = source as u32;
        Ok(())
    }
}

fn reserve<T>(
    values: &mut Vec<T>,
    additional: usize,
    maximum: usize,
    c: &Cursor<'_>,
    what: &'static str,
) -> Result<(), Error> {
    let needed = values
        .len()
        .checked_add(additional)
        .filter(|&n| n <= maximum)
        .ok_or_else(|| c.error(c.pos, ErrorKind::AllocationFailed(what)))?;
    if needed > values.capacity() {
        let capacity = needed
            .max(values.capacity().saturating_mul(2).max(4))
            .min(maximum);
        values
            .try_reserve_exact(capacity - values.len())
            .map_err(|_| c.error(c.pos, ErrorKind::AllocationFailed(what)))?;
    }
    Ok(())
}

fn push_operand<'a>(
    operands: &mut Vec<Operand<'a>>,
    operand: Operand<'a>,
    c: &Cursor<'_>,
) -> Result<(), Error> {
    reserve(operands, 1, c.bytes.len(), c, "command operands")?;
    operands.push(operand);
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

#[cfg(test)]
mod allocation_tests {
    use super::*;

    #[test]
    fn record_counts_are_checked_before_reserving() {
        let c = Cursor {
            bytes: &[],
            pos: 37,
            page: Some(7),
        };
        let mut records: Vec<Instruction> = Vec::new();
        let error = reserve(&mut records, 9, 8, &c, "instruction records").unwrap_err();
        assert_eq!(
            error.kind,
            ErrorKind::AllocationFailed("instruction records")
        );
        assert_eq!((error.page, error.offset), (Some(7), 37));
        assert_eq!(records.capacity(), 0);
    }

    #[test]
    fn allocation_capacity_failure_is_a_typed_error() {
        let c = Cursor {
            bytes: &[],
            pos: 32,
            page: Some(7),
        };
        let mut records: Vec<Instruction> = Vec::new();
        let error = reserve(
            &mut records,
            usize::MAX,
            usize::MAX,
            &c,
            "instruction records",
        )
        .unwrap_err();
        assert_eq!(
            error.kind,
            ErrorKind::AllocationFailed("instruction records")
        );
        assert_eq!(records.capacity(), 0);
    }

    #[test]
    fn views_do_not_persist_and_edits_only_store_the_changed_record() {
        let mut bytes = Vec::from(&b"S350"[..]);
        bytes.extend_from_slice(&32u32.to_le_bytes());
        bytes.extend_from_slice(&4129u32.to_le_bytes());
        bytes.extend_from_slice(&7u32.to_le_bytes());
        bytes.resize(32, 0);
        bytes.resize(4129, b'R');
        let mut page = Page::decode(&bytes).unwrap();
        assert_eq!(page.instructions.len(), 4097);
        assert!(page.instructions.records.capacity() <= bytes.len() - 32);
        for instruction in page.instructions.iter() {
            let instruction = instruction.unwrap();
            assert_eq!(instruction.raw, b"R");
            assert_eq!(
                instruction.raw.as_ptr(),
                bytes[instruction.offset as usize..].as_ptr()
            );
        }
        assert!(page.instructions.edits.is_empty());
        page.instructions
            .edit(17, |instruction| instruction.raw = &[])
            .unwrap();
        page.instructions
            .edit(17, |instruction| instruction.raw = b"R")
            .unwrap();
        assert_eq!(page.instructions.edits.len(), 1);
        assert_eq!(page.encode().unwrap(), bytes);
        assert!(page.instructions.get(4097).unwrap().is_none());
        assert!(matches!(
            page.instructions.edit(4097, |_| {}).unwrap_err().kind,
            ErrorKind::InvalidModel(_)
        ));
    }
}
