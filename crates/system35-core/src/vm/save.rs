//! Save I/O supplied by a host, with a private in-memory store for replay.

use super::{ErrorKind, Frame, Host, Location, Vm, reference};
use crate::asd::{self, GRAPHICS_BYTES, STRING_WIDTH};
use crate::sco::{Opcode, Operand};
use std::io;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteMode {
    /// QD opens an existing file without truncating its old tail.
    KeepTail,
    /// QC creates or replaces the destination with the source's entire file.
    Replace,
}

pub trait Store {
    fn read(&mut self, slot: u16) -> io::Result<Vec<u8>>;
    fn write(&mut self, slot: u16, bytes: &[u8], mode: WriteMode) -> io::Result<()>;
    /// QP writes its bytes in place in an existing slot. A write past the
    /// end extends the file; an empty write truncates it at `at`, like a
    /// zero-byte _hwrite.
    fn patch(&mut self, slot: u16, at: usize, bytes: &[u8]) -> io::Result<()>;
    fn modified(&mut self, slot: u16) -> io::Result<[u16; 6]>;
}

struct Entry {
    slot: u16,
    bytes: Vec<u8>,
    modified: [u16; 6],
}
#[derive(Default)]
pub(super) struct MemoryStore {
    entries: Vec<Entry>,
    time: [u16; 6],
}
fn copy(bytes: &[u8]) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    out.try_reserve_exact(bytes.len())
        .map_err(io::Error::other)?;
    out.extend_from_slice(bytes);
    Ok(out)
}
impl Store for MemoryStore {
    fn read(&mut self, slot: u16) -> io::Result<Vec<u8>> {
        copy(
            &self
                .entries
                .iter()
                .find(|e| e.slot == slot)
                .ok_or(io::ErrorKind::NotFound)?
                .bytes,
        )
    }
    fn write(&mut self, slot: u16, bytes: &[u8], mode: WriteMode) -> io::Result<()> {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.slot == slot) {
            if mode != WriteMode::KeepTail || bytes.len() >= entry.bytes.len() {
                entry.bytes = copy(bytes)?;
            } else {
                entry.bytes[..bytes.len()].copy_from_slice(bytes);
            }
            entry.modified = self.time;
        } else {
            self.entries.try_reserve(1).map_err(io::Error::other)?;
            self.entries.push(Entry {
                slot,
                bytes: copy(bytes)?,
                modified: self.time,
            });
        }
        Ok(())
    }
    fn patch(&mut self, slot: u16, at: usize, bytes: &[u8]) -> io::Result<()> {
        let entry = self
            .entries
            .iter_mut()
            .find(|e| e.slot == slot)
            .ok_or(io::ErrorKind::NotFound)?;
        let end = at + bytes.len();
        if end > entry.bytes.len() {
            entry
                .bytes
                .try_reserve_exact(end - entry.bytes.len())
                .map_err(io::Error::other)?;
            entry.bytes.resize(end, 0);
        }
        entry.bytes[at..end].copy_from_slice(bytes);
        if bytes.is_empty() {
            entry.bytes.truncate(at);
        }
        entry.modified = self.time;
        Ok(())
    }
    fn modified(&mut self, slot: u16) -> io::Result<[u16; 6]> {
        self.entries
            .iter()
            .find(|e| e.slot == slot)
            .map(|e| e.modified)
            .ok_or(io::ErrorKind::NotFound.into())
    }
}

pub(super) fn slot(number: u16) -> u16 {
    number.saturating_sub(1).min(25)
}

/// Virtual local time starts on 2000-01-01; a u32 millisecond clock spans 49 days.
fn timestamp(ticks: u32) -> [u16; 6] {
    let seconds = ticks / 1000;
    let days = seconds / 86400;
    let (month, day) = if days < 31 {
        (1, days + 1)
    } else {
        (2, days - 30)
    };
    [
        2000,
        month,
        day as u16,
        (seconds / 3600 % 24) as u16,
        (seconds / 60 % 60) as u16,
        (seconds % 60) as u16,
    ]
}

impl Vm {
    fn store<T>(
        &mut self,
        host: &mut impl Host,
        operation: impl FnOnce(&mut dyn Store) -> io::Result<T>,
    ) -> io::Result<T> {
        self.saves.time = timestamp(host.ticks());
        match host.save_store() {
            Some(store) => operation(store),
            None => operation(&mut self.saves),
        }
    }

    /// Serialize precisely the state covered by the native QD command.
    pub fn save_bytes(&self) -> Result<Vec<u8>, asd::Error> {
        let mut stack = Vec::new();
        stack
            .try_reserve_exact(self.stack_bytes)
            .map_err(|_| asd::Error::Allocation)?;
        let mut state = [0u16; 5];
        state[2] = self.stack_reserved;
        for frame in &self.stack {
            match frame {
                Frame::Words { values, base } => {
                    for value in values {
                        stack.extend(value.to_le_bytes());
                    }
                    stack.extend(base.to_le_bytes());
                    stack.extend((values.len() as u16).to_le_bytes());
                    stack.push(0xdd);
                    state[4] += values.len() as u16;
                }
                Frame::Call {
                    location,
                    page_call,
                } => {
                    stack.extend(state[4].to_le_bytes());
                    if *page_call {
                        stack.extend(state[3].to_le_bytes());
                        stack.extend((location.page + 1).to_le_bytes());
                        state[0] += 1;
                        state[3] = 0;
                    } else {
                        state[1] += 1;
                        state[3] += 1;
                    }
                    stack.extend(location.offset.to_le_bytes());
                    stack.push(if *page_call { 0xff } else { 0xee });
                    state[4] = 0;
                }
            }
        }
        let mut arrays = Vec::new();
        arrays
            .try_reserve_exact(256)
            .map_err(|_| asd::Error::Allocation)?;
        for (slot, words) in self.memory.arrays.iter().enumerate() {
            if self.memory.saved_arrays[slot] {
                arrays.push(asd::WriteArray {
                    slot: slot as u8,
                    words: &words[..words.len().saturating_sub(2)],
                });
            }
        }
        asd::State {
            title: &self.save_title,
            page: self.page + 1,
            pc: self
                .offset
                .ok_or(asd::Error::Bounds("unresolved page entry"))?,
            variables: &self.memory.values,
            graphics: &self.saved_graphics,
            strings: &self.memory.strings,
            arrays: &arrays,
            stack_state: state,
            stack: &stack,
        }
        .encode()
    }

    /// Loading keeps live aliases and allocations, just like the native LD.
    /// Validate every transfer before changing the VM or its graphics host.
    pub fn load_bytes(&mut self, bytes: &[u8], host: &mut impl Host) -> Result<(), ErrorKind> {
        let saved = asd::Save::read(bytes).map_err(ErrorKind::Save)?;
        let mut memory = self.memory.snapshot()?;
        for (i, value) in memory.values.iter_mut().enumerate() {
            *value = asd::word(saved.variables, i * 2).map_err(ErrorKind::Save)?;
        }
        for (out, input) in memory
            .strings
            .iter_mut()
            .zip(saved.strings.as_chunks::<STRING_WIDTH>().0)
        {
            // String commands refuse overruns, so a slot without NUL can only
            // come from a damaged file; native code would read into the next.
            if !input.contains(&0) {
                return Err(ErrorKind::Save(asd::Error::Bounds("unterminated string")));
            }
            out.copy_from_slice(input);
        }
        for array in &saved.arrays {
            let target = &mut memory.arrays[usize::from(array.slot)];
            let count = target.len().saturating_sub(2);
            if count * 2 > array.bytes.len() {
                return Err(ErrorKind::Save(asd::Error::Bounds("live array size")));
            }
            for (i, value) in target[..count].iter_mut().enumerate() {
                *value = asd::word(array.bytes, i * 2).map_err(ErrorKind::Save)?;
            }
        }
        let mut stack = Vec::new();
        stack
            .try_reserve_exact(saved.stack.len() / 5)
            .map_err(|_| ErrorKind::Allocation("saved stack"))?;
        let mut end = saved.stack.len();
        let mut page = saved.page - 1;
        while end != 0 {
            match saved.stack[end - 1] {
                0xdd => {
                    let count =
                        usize::from(asd::word(saved.stack, end - 3).map_err(ErrorKind::Save)?);
                    let base = asd::word(saved.stack, end - 5).map_err(ErrorKind::Save)?;
                    let start = end - 5 - count * 2;
                    let mut values = super::memory::filled(count, 0)?;
                    for (i, value) in values.iter_mut().enumerate() {
                        *value = asd::word(saved.stack, start + i * 2).map_err(ErrorKind::Save)?;
                    }
                    stack.push(Frame::Words { values, base });
                    end = start;
                }
                tag => {
                    let page_call = tag == 0xff;
                    let size = if page_call { 13 } else { 7 };
                    if page_call {
                        page = u32::from_le_bytes(
                            saved.stack[end - 9..end - 5]
                                .try_into()
                                .map_err(|_| ErrorKind::Operand)?,
                        ) - 1;
                    }
                    let offset = u32::from_le_bytes(
                        saved.stack[end - 5..end - 1]
                            .try_into()
                            .map_err(|_| ErrorKind::Operand)?,
                    );
                    stack.push(Frame::Call {
                        location: Location { page, offset },
                        page_call,
                    });
                    end -= size;
                }
            }
        }
        stack.reverse();
        let resumed = Location {
            page: saved.page - 1,
            offset: saved.pc,
        };
        let returns = stack.iter().filter_map(|frame| match frame {
            Frame::Call { location, .. } => Some(*location),
            Frame::Words { .. } => None,
        });
        for location in std::iter::once(resumed).chain(returns) {
            if !host.scenario_location(location) {
                return Err(ErrorKind::Save(asd::Error::Bounds("scenario location")));
            }
        }
        let mut graphics = [0; GRAPHICS_BYTES];
        graphics.copy_from_slice(saved.graphics);
        host.restore_graphics(&graphics)?;
        self.text.restore(&graphics);
        self.memory = memory;
        self.stack = stack;
        self.stack_bytes = saved.stack.len();
        self.stack_reserved = saved.stack_state[2];
        self.saved_graphics = graphics;
        self.page = saved.page - 1;
        self.offset = Some(saved.pc);
        Ok(())
    }

    pub(super) fn save_command(
        &mut self,
        host: &mut impl Host,
        opcode: Opcode,
        operands: &[Operand<'_>],
    ) -> Result<bool, ErrorKind> {
        let number = self.value(operands, 0)?;
        let slot = slot(number);
        let mut status = 255;
        match opcode.bytes() {
            b"QD" => {
                let bytes = self.save_bytes().map_err(ErrorKind::Save)?;
                // _hwrite(..., 0) truncates at the current position. Empty
                // marked arrays and the final empty stack remove the old tail.
                let truncate = self.stack_bytes == 0
                    || self
                        .memory
                        .arrays
                        .iter()
                        .enumerate()
                        .any(|(i, a)| self.memory.saved_arrays[i] && a.len() <= 2);
                let mode = if truncate {
                    WriteMode::Replace
                } else {
                    WriteMode::KeepTail
                };
                match self.store(host, |store| store.write(slot, &bytes, mode)) {
                    Ok(()) => status = 1,
                    Err(e) => host.save_notice(&e.to_string()),
                }
                host.command(opcode, &[number], None);
            }
            b"LD" => {
                if let Some(bytes) = self.read_save(host, slot) {
                    match self.load_bytes(&bytes, host) {
                        Ok(()) => status = 0,
                        Err(e) => host.save_notice(&format!("{e:?}")),
                    }
                }
            }
            b"QC" => {
                let source = slot_from_operand(self, operands, 1)?;
                if let Some(bytes) = self.read_save(host, source) {
                    match self.store(host, |store| store.write(slot, &bytes, WriteMode::Replace)) {
                        Ok(()) => status = 1,
                        Err(e) => host.save_notice(&e.to_string()),
                    }
                }
            }
            b"LP" | b"QP" => {
                let variable = reference(operands, 1)?;
                let count = self.value(operands, 2)?;
                if let Some(mut bytes) = self.read_save(host, slot) {
                    let write = opcode.bytes() == b"QP";
                    match self.transfer(&mut bytes, variable, count, write) {
                        Ok(_) if !write => status = 0,
                        Ok(None) => status = 1,
                        Ok(Some(changed)) => match self.store(host, |store| {
                            store.patch(slot, changed.start, &bytes[changed])
                        }) {
                            Ok(()) => status = 1,
                            Err(e) => host.save_notice(&e.to_string()),
                        },
                        Err(e) => host.save_notice(&format!("{e:?}")),
                    }
                }
            }
            b"LT" | b"QT" => {
                let variable = reference(operands, 1)?;
                let time = match self.store(host, |store| store.modified(slot)) {
                    Ok(time) => {
                        status = 0;
                        time
                    }
                    Err(e) => {
                        if e.kind() != io::ErrorKind::NotFound {
                            host.save_notice(&e.to_string());
                        }
                        [0; 6]
                    }
                };
                self.memory.write_words(variable, &time)?;
            }
            _ => return Err(ErrorKind::Operand),
        }
        self.memory.write(0, status)?;
        Ok(false)
    }

    fn read_save(&mut self, host: &mut impl Host, slot: u16) -> Option<Vec<u8>> {
        match self.store(host, |store| store.read(slot)) {
            Ok(bytes) => Some(bytes),
            Err(e) => {
                if e.kind() != io::ErrorKind::NotFound {
                    host.save_notice(&e.to_string());
                }
                None
            }
        }
    }

    /// LP and QP follow the native 0x41A65B and 0x4241ED seeks. They read
    /// only the header fields and the bytes they transfer. A short file
    /// transfers the bytes still present; nothing else is validated.
    /// A write returns the range of `bytes` it changed, empty after a
    /// truncation.
    fn transfer(
        &mut self,
        bytes: &mut Vec<u8>,
        variable: u16,
        count: u16,
        write: bool,
    ) -> Result<Option<std::ops::Range<usize>>, ErrorKind> {
        let index = usize::from(variable);
        let alias = *self
            .memory
            .aliases
            .get(index)
            .ok_or(ErrorKind::Bounds("save variable"))?;
        let (file_at, memory_at, length, words) = if let Some(alias) = alias {
            let Some(data) = array_data(bytes, alias.array) else {
                return Ok(None);
            };
            let offset = usize::from(
                *self
                    .memory
                    .values
                    .get(usize::from(alias.base))
                    .ok_or(ErrorKind::Bounds("save array base"))?,
            ) + usize::from(alias.offset);
            let Some(file_at) = data.checked_add(offset) else {
                return Ok(None);
            };
            (
                file_at,
                offset * 2,
                usize::from(count),
                self.memory
                    .arrays
                    .get_mut(usize::from(alias.array))
                    .ok_or(ErrorKind::Bounds("save array"))?,
            )
        } else {
            let Some(file_at) = dword(bytes, 144).and_then(|b| b.checked_add(16 + index * 2))
            else {
                return Ok(None);
            };
            (
                file_at,
                index * 2,
                usize::from(count) * 2,
                &mut self.memory.values,
            )
        };
        if memory_at + length > words.len() * 2
            || (alias.is_none() && index + usize::from(count) > asd::VARIABLES)
        {
            return Err(ErrorKind::Bounds("save word span"));
        }
        if !write {
            let present = bytes.len().saturating_sub(file_at).min(length);
            for i in 0..present {
                let at = memory_at + i;
                let shift = (at % 2) * 8;
                words[at / 2] =
                    (words[at / 2] & !(255 << shift)) | (u16::from(bytes[file_at + i]) << shift);
            }
            return Ok(None);
        }
        let end = file_at.saturating_add(length);
        if end > asd::MAX_BYTES {
            return Err(ErrorKind::Bounds("save word span"));
        }
        if end > bytes.len() {
            // A write after a seek past the end extends the file.
            bytes
                .try_reserve_exact(end - bytes.len())
                .map_err(|_| ErrorKind::Allocation("save file"))?;
            bytes.resize(end, 0);
        }
        for i in 0..length {
            let at = memory_at + i;
            bytes[file_at + i] = (words[at / 2] >> ((at % 2) * 8)) as u8;
        }
        if length == 0 {
            bytes.truncate(file_at);
        }
        Ok(Some(file_at..end))
    }

    pub(super) fn save_graphics_command(&mut self, opcode: Opcode, values: &[u16]) {
        let mut put = |at: usize, value: u16| {
            self.saved_graphics[at..at + 2].copy_from_slice(&value.to_le_bytes());
        };
        match (opcode.bytes(), values) {
            (b"ZM", &[n]) => put(2, n),
            (b"ZS", &[n]) => put(0, n),
            (b"ZC", &[mode @ 0..=6, n]) => put(4 + usize::from(mode) * 2, n),
            ([b'B', mode @ (1 | 3)], &[slot @ 1..=100, x, y, w, h, save]) => {
                let at = 20 + if *mode == 3 { 101 * 16 } else { 0 } + usize::from(slot - 1) * 16;
                for (i, value) in [
                    x,
                    y,
                    x.wrapping_add(w).wrapping_sub(1),
                    y.wrapping_add(h).wrapping_sub(1),
                    save,
                ]
                .into_iter()
                .enumerate()
                {
                    put(at + 2 * i, value);
                }
            }
            _ => {}
        }
    }
}

fn dword(bytes: &[u8], at: usize) -> Option<usize> {
    let value = bytes.get(at..at.checked_add(4)?)?;
    usize::try_from(u32::from_le_bytes(value.try_into().ok()?)).ok()
}

/// Native 0x4240AE: the array block offset is at 160 and its entry count at
/// block + 4. Entries of slot, count, data offset and a reserved dword
/// follow at block + 16.
fn array_data(bytes: &[u8], slot: u16) -> Option<usize> {
    let block = dword(bytes, 160)?;
    let count = dword(bytes, block.checked_add(4)?)?;
    for i in 0..count {
        let entry = block.checked_add(16)?.checked_add(i.checked_mul(16)?)?;
        if dword(bytes, entry)? == usize::from(slot) {
            return dword(bytes, entry.checked_add(8)?);
        }
    }
    None
}

fn slot_from_operand(vm: &Vm, operands: &[Operand<'_>], index: usize) -> Result<u16, ErrorKind> {
    Ok(slot(vm.value(operands, index)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::memory::Alias;
    struct Environment;
    impl Host for Environment {
        fn command(&mut self, _: Opcode, _: &[u16], _: Option<&[u8]>) {}
        fn ticks(&self) -> u32 {
            0
        }
        fn advance(&mut self, _: u32) {}
        fn random(&mut self, _: u16) -> u16 {
            1
        }
    }

    #[test]
    fn full_round_trip_restores_native_regions_and_keeps_unsaved_live_state() {
        let mut vm = Vm::new(100).unwrap();
        vm.offset = Some(32);
        vm.memory.values[10] = 700;
        vm.memory.set_string(1, b"longer").unwrap();
        vm.memory.set_string(1, b"a").unwrap();
        vm.memory.allocate(1, 4).unwrap();
        vm.memory.saved_arrays[1] = true;
        vm.memory.arrays[1].copy_from_slice(&[1, 2, 3, 4, 5, 6]);
        vm.stack.push(Frame::Words {
            base: 10,
            values: vec![4, 5],
        });
        vm.stack_bytes = 9;
        vm.push(false).unwrap();
        vm.page = 12;
        vm.offset = Some(0x148f);
        vm.push(true).unwrap();
        vm.page = 33;
        vm.offset = Some(0xbf);
        let bytes = vm.save_bytes().unwrap();
        assert_eq!(
            asd::Save::read(&bytes).unwrap().stack_state,
            [1, 1, 0, 0, 0]
        );
        vm.memory.values[10] = 900;
        vm.memory.strings[0].fill(0);
        vm.memory.arrays[1].fill(99);
        vm.memory.aliases[2] = Some(Alias {
            base: 1,
            offset: 0,
            array: 1,
        });
        vm.load_bytes(&bytes, &mut Environment).unwrap();
        assert_eq!(vm.memory.values[10], 700);
        assert_eq!(&vm.memory.strings[0][..7], b"a\0nger\0");
        assert_eq!(vm.memory.arrays[1], [1, 2, 3, 4, 99, 99]);
        assert!(vm.memory.aliases[2].is_some());
        assert_eq!(vm.save_bytes().unwrap(), bytes);
        vm.pop(true).unwrap();
        vm.pop(false).unwrap();
        assert!(matches!(&vm.stack[0],Frame::Words{base:10,values} if values == &[4,5]));
    }

    #[test]
    fn partial_array_transfers_keep_byte_units_and_the_unsaved_dc_padding() {
        let mut vm = Vm::new(100).unwrap();
        vm.offset = Some(32);
        vm.memory.allocate(1, 4).unwrap();
        vm.memory.saved_arrays[1] = true;
        vm.memory.arrays[1][..4].copy_from_slice(&[0x1122, 0x3344, 0x5566, 0x7788]);
        vm.memory.aliases[2] = Some(Alias {
            base: 1,
            offset: 1,
            array: 1,
        });
        let mut bytes = vm.save_bytes().unwrap();
        vm.memory.arrays[1].fill(0xaabb);
        vm.transfer(&mut bytes, 2, 3, false).unwrap();
        assert_eq!(&vm.memory.arrays[1][..4], &[0xaabb, 0x4411, 0xaa33, 0xaabb]);
        vm.memory.arrays[1][1] = 0x99ee;
        vm.transfer(&mut bytes, 2, 1, true).unwrap();
        assert_eq!(
            &asd::Save::read(&bytes).unwrap().arrays[0].bytes[..4],
            &[0x22, 0xee, 0x44, 0x33]
        );
        for write in [false, true] {
            assert!(vm.transfer(&mut bytes, 2, 11, write).is_err());
        }
    }

    #[test]
    fn a_saved_pc_or_return_outside_the_scenario_is_refused_before_loading() {
        struct Pages;
        impl Host for Pages {
            fn command(&mut self, _: Opcode, _: &[u16], _: Option<&[u8]>) {}
            fn ticks(&self) -> u32 {
                0
            }
            fn advance(&mut self, _: u32) {}
            fn random(&mut self, _: u16) -> u16 {
                1
            }
            fn scenario_location(&mut self, location: Location) -> bool {
                location.page == 0 && location.offset < 100
            }
        }
        let mut vm = Vm::new(100).unwrap();
        vm.offset = Some(32);
        let good = vm.save_bytes().unwrap();
        vm.stack.push(Frame::Call {
            location: Location {
                page: 7,
                offset: 40,
            },
            page_call: true,
        });
        vm.stack_bytes = 13;
        let bad_return = vm.save_bytes().unwrap();
        let mut bad_page = good.clone();
        bad_page[128..132].copy_from_slice(&60000u32.to_le_bytes());
        let mut bad_pc = good.clone();
        bad_pc[132..136].copy_from_slice(&0xffff_ff00u32.to_le_bytes());
        let mut vm = Vm::new(100).unwrap();
        vm.memory.values[10] = 900;
        for bytes in [&bad_page, &bad_pc, &bad_return] {
            assert!(vm.load_bytes(bytes, &mut Pages).is_err());
            assert_eq!(vm.memory.values[10], 900);
        }
        vm.load_bytes(&good, &mut Pages).unwrap();
        assert_eq!(vm.memory.values[10], 0);
    }

    #[test]
    fn a_saved_string_without_a_terminator_is_refused_before_loading() {
        let mut vm = Vm::new(100).unwrap();
        vm.offset = Some(32);
        vm.memory.strings[1] = [b'a'; STRING_WIDTH];
        let bad = vm.save_bytes().unwrap();
        vm.memory.strings[1][STRING_WIDTH - 1] = 0;
        let good = vm.save_bytes().unwrap();
        let mut vm = Vm::new(100).unwrap();
        vm.memory.values[10] = 900;
        assert!(vm.load_bytes(&bad, &mut Environment).is_err());
        assert_eq!(vm.memory.values[10], 900);
        vm.load_bytes(&good, &mut Environment).unwrap();
        assert_eq!(vm.memory.string(2).unwrap().len(), STRING_WIDTH - 1);
    }

    #[test]
    fn failed_load_is_atomic_and_copy_replaces_while_qd_keeps_the_old_tail() {
        let mut vm = Vm::new(100).unwrap();
        vm.offset = Some(32);
        vm.memory.allocate(1, 4).unwrap();
        vm.memory.saved_arrays[1] = true;
        let bytes = vm.save_bytes().unwrap();
        vm.memory.allocate(1, 5).unwrap();
        vm.memory.values[10] = 900;
        assert!(vm.load_bytes(&bytes, &mut Environment).is_err());
        assert_eq!(vm.memory.values[10], 900);
        let mut store = MemoryStore::default();
        store.write(0, &[1, 2, 3, 4], WriteMode::KeepTail).unwrap();
        store.write(0, &[5], WriteMode::KeepTail).unwrap();
        assert_eq!(store.read(0).unwrap(), [5, 2, 3, 4]);
        store.write(0, &[6], WriteMode::Replace).unwrap();
        assert_eq!(store.read(0).unwrap(), [6]);
    }

    #[test]
    fn zero_length_native_writes_truncate_but_a_missing_array_does_not_write() {
        use crate::sco::ExecutablePage;
        let mut page = b"S350".to_vec();
        page.extend(32u32.to_le_bytes());
        page.extend(39u32.to_le_bytes());
        page.resize(32, 0);
        page.extend(b"QD\x41\x7fZZ\0");
        let page = ExecutablePage::decode(&page).unwrap();
        for (empty_stack, empty_array) in [(false, false), (true, false), (false, true)] {
            let mut vm = Vm::new(100).unwrap();
            vm.offset = Some(32);
            if !empty_stack {
                vm.stack.push(Frame::Words {
                    base: 10,
                    values: vec![9],
                });
                vm.stack_bytes = 7;
            }
            if empty_array {
                vm.memory.allocate(1, 0).unwrap();
                vm.memory.saved_arrays[1] = true;
            }
            let mut old = vm.save_bytes().unwrap();
            let size = old.len();
            old.extend([0x5a; 23]);
            vm.saves.write(0, &old, WriteMode::Replace).unwrap();
            vm.step(&page, &mut Environment).unwrap();
            let actual = vm.saves.read(0).unwrap();
            assert_eq!(
                actual.len(),
                size + if empty_stack || empty_array { 0 } else { 23 }
            );
            if !empty_stack && !empty_array {
                assert_eq!(&actual[size..], &[0x5a; 23]);
            }
        }
        let mut vm = Vm::new(100).unwrap();
        vm.offset = Some(32);
        let mut bytes = vm.save_bytes().unwrap();
        assert_eq!(
            vm.transfer(&mut bytes, 10, 0, true).unwrap(),
            Some(292..292)
        );
        assert_eq!(bytes.len(), 256 + 16 + 20);
        vm.memory.allocate(1, 4).unwrap();
        vm.memory.aliases[2] = Some(Alias {
            base: 1,
            offset: 0,
            array: 1,
        });
        let mut bytes = vm.save_bytes().unwrap();
        let old = bytes.clone();
        assert_eq!(vm.transfer(&mut bytes, 2, 1, true).unwrap(), None);
        assert_eq!(bytes, old);
    }
}
