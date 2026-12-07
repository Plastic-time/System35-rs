//! Version 2 ASD save files. All offsets are absolute, little endian.

use std::fmt;

pub const VARIABLES: usize = 8192;
pub const GRAPHICS_BYTES: usize = 3252;
pub const STRING_COUNT: usize = 5000;
pub const STRING_WIDTH: usize = 50;
pub const STACK_BYTES: usize = 8192;
pub const MAX_BYTES: usize = 35 * 1024 * 1024;
const VARIABLE_BYTES: usize = VARIABLES * 2 + GRAPHICS_BYTES;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Truncated,
    Version(u32),
    Bounds(&'static str),
    Allocation,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("truncated ASD save"),
            Self::Version(n) => write!(f, "unsupported ASD version {n}"),
            Self::Bounds(field) => write!(f, "invalid ASD {field}"),
            Self::Allocation => f.write_str("cannot allocate ASD save"),
        }
    }
}
impl std::error::Error for Error {}

fn span(bytes: &[u8], at: usize, size: usize) -> Result<&[u8], Error> {
    bytes
        .get(at..at.checked_add(size).ok_or(Error::Truncated)?)
        .ok_or(Error::Truncated)
}
pub(crate) fn word(bytes: &[u8], at: usize) -> Result<u16, Error> {
    let b = span(bytes, at, 2)?;
    Ok(u16::from_le_bytes([b[0], b[1]]))
}
fn dword(bytes: &[u8], at: usize) -> Result<usize, Error> {
    let b = span(bytes, at, 4)?;
    usize::try_from(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .map_err(|_| Error::Bounds("offset"))
}
fn put32(bytes: &mut [u8], at: usize, n: usize) {
    bytes[at..at + 4].copy_from_slice(&(n as u32).to_le_bytes());
}

#[derive(Debug)]
pub struct Array<'a> {
    pub slot: u8,
    pub bytes: &'a [u8],
    pub offset: usize,
}

/// A checked view. Unknown header bytes and a previous larger save's tail
/// remain in the backing bytes; the original checks only the version field.
#[derive(Debug)]
pub struct Save<'a> {
    pub page: u32,
    pub pc: u32,
    pub variables: &'a [u8],
    pub graphics: &'a [u8],
    pub strings: &'a [u8],
    pub arrays: Vec<Array<'a>>,
    pub stack_state: [u16; 5],
    pub stack: &'a [u8],
}

impl<'a> Save<'a> {
    pub fn read(bytes: &'a [u8]) -> Result<Self, Error> {
        span(bytes, 0, 256)?;
        if bytes.len() > MAX_BYTES {
            return Err(Error::Bounds("file size"));
        }
        let version = dword(bytes, 92)? as u32;
        if version != 2 {
            return Err(Error::Version(version));
        }
        let page = dword(bytes, 128)? as u32;
        if page == 0 {
            return Err(Error::Bounds("page"));
        }
        let pc = dword(bytes, 132)? as u32;
        let mut ranges = [(0, 256); 4];
        for (i, range) in ranges.iter_mut().enumerate() {
            let start = dword(bytes, 144 + i * 8)?;
            let declared = dword(bytes, 148 + i * 8)?;
            let size = declared
                .checked_add(if i < 2 { 16 } else { 0 })
                .ok_or(Error::Truncated)?;
            span(bytes, start, size)?;
            if start < 256 {
                return Err(Error::Bounds("block offset"));
            }
            *range = (start, start + size);
        }
        for i in 0..4 {
            for j in 0..i {
                if ranges[i].0 < ranges[j].1 && ranges[j].0 < ranges[i].1 {
                    return Err(Error::Bounds("overlapping blocks"));
                }
            }
        }
        let (v, vend) = ranges[0];
        if vend - v != 16 + VARIABLE_BYTES || dword(bytes, v)? != VARIABLES {
            return Err(Error::Bounds("variable block"));
        }
        let (s, send) = ranges[1];
        if send - s != 16 + STRING_COUNT * STRING_WIDTH
            || dword(bytes, s)? != STRING_COUNT
            || dword(bytes, s + 4)? != STRING_WIDTH
        {
            return Err(Error::Bounds("string block"));
        }
        let (a, aend) = ranges[2];
        let total = dword(span(bytes, a, aend - a)?, 0)?;
        let count = dword(bytes, a + 4)?;
        if count > 256 {
            return Err(Error::Bounds("array count"));
        }
        let header = 16 + count * 16;
        if aend - a < header
            || aend - a - header != total.checked_mul(2).ok_or(Error::Bounds("array size"))?
        {
            return Err(Error::Bounds("array block"));
        }
        let mut arrays = Vec::new();
        arrays
            .try_reserve_exact(count)
            .map_err(|_| Error::Allocation)?;
        let mut words = 0;
        for i in 0..count {
            let entry = a + 16 + i * 16;
            let slot = dword(bytes, entry)?;
            let n = dword(bytes, entry + 4)?;
            let at = dword(bytes, entry + 8)?;
            if slot > 255 || n > 65535 || at < a + header || at > aend || n * 2 > aend - at {
                return Err(Error::Bounds("array entry"));
            }
            if arrays.iter().any(|other: &Array<'_>| {
                other.slot as usize == slot
                    || (at < other.offset + other.bytes.len() && other.offset < at + n * 2)
            }) {
                return Err(Error::Bounds("overlapping arrays"));
            }
            words += n;
            arrays.push(Array {
                slot: slot as u8,
                bytes: span(bytes, at, n * 2)?,
                offset: at,
            });
        }
        if words != total {
            return Err(Error::Bounds("array word count"));
        }
        let (t, tend) = ranges[3];
        let block = span(bytes, t, tend - t)?;
        if block.len() < 42 || dword(block, 0)? != 10 {
            return Err(Error::Bounds("stack state"));
        }
        let used = dword(block, 26)?;
        if used > STACK_BYTES || block.len() - 42 != used {
            return Err(Error::Bounds("stack size"));
        }
        let mut stack_state = [0; 5];
        for (i, value) in stack_state.iter_mut().enumerate() {
            *value = word(block, 16 + i * 2)?;
        }
        validate_stack(&block[42..], stack_state)?;
        Ok(Self {
            page,
            pc,
            variables: span(bytes, v + 16, VARIABLES * 2)?,
            graphics: span(bytes, v + 16 + VARIABLES * 2, GRAPHICS_BYTES)?,
            strings: span(bytes, s + 16, STRING_COUNT * STRING_WIDTH)?,
            arrays,
            stack_state,
            stack: &block[42..],
        })
    }
}

/// The serialized graphics region before any ZM, ZS, ZC, B1 or B3: the
/// native initialized DATA at 0x4358B8 (sizes and colours, then window 1 of
/// the choice and text tables).
pub fn default_graphics() -> [u8; GRAPHICS_BYTES] {
    let mut bytes = [0; GRAPHICS_BYTES];
    for (i, value) in [16u16, 16, 0, 255, 255, 255, 0, 255, 0, 0]
        .into_iter()
        .enumerate()
    {
        bytes[2 * i..2 * i + 2].copy_from_slice(&value.to_le_bytes());
    }
    for (at, rect) in [
        (20, [450u16, 100, 599, 199, 1]),
        (20 + 101 * 16, [100, 300, 499, 389, 1]),
    ] {
        for (i, value) in rect.into_iter().enumerate() {
            bytes[at + 2 * i..at + 2 * i + 2].copy_from_slice(&value.to_le_bytes());
        }
    }
    bytes
}

pub struct WriteArray<'a> {
    pub slot: u8,
    pub words: &'a [u16],
}
pub struct State<'a> {
    pub title: &'a [u8],
    /// Native one-based page number.
    pub page: u32,
    pub pc: u32,
    pub variables: &'a [u16],
    pub graphics: &'a [u8; GRAPHICS_BYTES],
    pub strings: &'a [[u8; STRING_WIDTH]],
    pub arrays: &'a [WriteArray<'a>],
    pub stack_state: [u16; 5],
    pub stack: &'a [u8],
}

impl State<'_> {
    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        if self.title.len() > 32
            || self.page == 0
            || self.variables.len() != VARIABLES
            || self.strings.len() != STRING_COUNT
            || self.arrays.len() > 256
            || self.stack.len() > STACK_BYTES
        {
            return Err(Error::Bounds("state dimensions"));
        }
        let mut seen = [false; 256];
        let mut total = 0;
        for array in self.arrays {
            if seen[array.slot as usize] || array.words.len() > 65535 {
                return Err(Error::Bounds("array entry"));
            }
            seen[array.slot as usize] = true;
            total += array.words.len();
        }
        let v = 256;
        let s = v + 16 + VARIABLE_BYTES;
        let a = s + 16 + STRING_COUNT * STRING_WIDTH;
        let array_bytes = 16 + self.arrays.len() * 16 + total * 2;
        let t = a + array_bytes;
        let length = t + 42 + self.stack.len();
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(length)
            .map_err(|_| Error::Allocation)?;
        bytes.resize(length, 0);
        validate_stack(self.stack, self.stack_state)?;
        // Format identifier, including its terminating zero padding (0x4383dc).
        const SIGNATURE: &[u8] =
            b"This is save data for System3.5 Win95 For NACT/ADV system       (C) 1996 ALICE-SOFT";
        bytes[..SIGNATURE.len()].copy_from_slice(SIGNATURE);
        put32(&mut bytes, 92, 2);
        bytes[96..96 + self.title.len()].copy_from_slice(self.title);
        put32(&mut bytes, 128, self.page as usize);
        put32(&mut bytes, 132, self.pc as usize);
        for (i, (offset, len)) in [
            (v, VARIABLE_BYTES),
            (s, STRING_COUNT * STRING_WIDTH),
            (a, array_bytes),
            (t, 42 + self.stack.len()),
        ]
        .into_iter()
        .enumerate()
        {
            put32(&mut bytes, 144 + i * 8, offset);
            put32(&mut bytes, 148 + i * 8, len);
        }
        put32(&mut bytes, v, VARIABLES);
        for (i, value) in self.variables.iter().enumerate() {
            bytes[v + 16 + i * 2..v + 18 + i * 2].copy_from_slice(&value.to_le_bytes());
        }
        bytes[v + 16 + VARIABLES * 2..s].copy_from_slice(self.graphics);
        put32(&mut bytes, s, STRING_COUNT);
        put32(&mut bytes, s + 4, STRING_WIDTH);
        for (i, string) in self.strings.iter().enumerate() {
            bytes[s + 16 + i * STRING_WIDTH..s + 16 + (i + 1) * STRING_WIDTH]
                .copy_from_slice(string);
        }
        put32(&mut bytes, a, total);
        put32(&mut bytes, a + 4, self.arrays.len());
        let mut at = a + 16 + self.arrays.len() * 16;
        for (i, array) in self.arrays.iter().enumerate() {
            let entry = a + 16 + i * 16;
            put32(&mut bytes, entry, array.slot as usize);
            put32(&mut bytes, entry + 4, array.words.len());
            put32(&mut bytes, entry + 8, at);
            for value in array.words {
                bytes[at..at + 2].copy_from_slice(&value.to_le_bytes());
                at += 2;
            }
        }
        put32(&mut bytes, t, 10);
        for (i, value) in self.stack_state.iter().enumerate() {
            bytes[t + 16 + i * 2..t + 18 + i * 2].copy_from_slice(&value.to_le_bytes());
        }
        put32(&mut bytes, t + 26, self.stack.len());
        bytes[t + 42..].copy_from_slice(self.stack);
        Ok(bytes)
    }
}

/// Unwind native markers and counters without allocating from their values.
fn validate_stack(bytes: &[u8], mut state: [u16; 5]) -> Result<(), Error> {
    let mut end = bytes.len();
    let invalid = Error::Bounds("stack markers or counters");
    while end != 0 {
        match bytes[end - 1] {
            0xff if end >= 13 => {
                if state[3] != 0 || state[4] != 0 || dword(bytes, end - 9)? == 0 {
                    return Err(invalid);
                }
                state[0] = state[0].checked_sub(1).ok_or(invalid)?;
                state[4] = word(bytes, end - 13)?;
                state[3] = word(bytes, end - 11)?;
                end -= 13;
            }
            0xee if end >= 7 => {
                if state[4] != 0 {
                    return Err(invalid);
                }
                state[1] = state[1].checked_sub(1).ok_or(invalid)?;
                state[3] = state[3].checked_sub(1).ok_or(invalid)?;
                state[4] = word(bytes, end - 7)?;
                end -= 7;
            }
            0xdd if end >= 5 => {
                let n = word(bytes, end - 3)?;
                state[4] = state[4].checked_sub(n).ok_or(invalid)?;
                end = end.checked_sub(5 + 2 * usize::from(n)).ok_or(invalid)?;
            }
            _ => return Err(invalid),
        }
    }
    if state[0] != 0 || state[1] != 0 || state[3] != 0 || state[4] != 0 {
        return Err(invalid);
    }
    Ok(())
}
