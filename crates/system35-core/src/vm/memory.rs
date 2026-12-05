use super::ErrorKind;

const VARIABLES: usize = 8192;
const STRINGS: usize = 5000;
const STRING_BYTES: usize = 50;

#[derive(Clone, Copy, Default)]
pub(super) struct Alias {
    pub base: u16,
    pub offset: u16,
    pub array: u16,
}

pub(super) struct Memory {
    pub values: Vec<u16>,
    pub aliases: Vec<Option<Alias>>,
    pub arrays: [Vec<u16>; 256],
    pub strings: Vec<Vec<u8>>,
}

pub(super) fn filled<T: Clone>(count: usize, value: T) -> Result<Vec<T>, ErrorKind> {
    let mut result = Vec::new();
    result
        .try_reserve_exact(count)
        .map_err(|_| ErrorKind::Allocation("VM memory"))?;
    result.resize(count, value);
    Ok(result)
}

fn copied<T: Clone>(values: &[T]) -> Result<Vec<T>, ErrorKind> {
    let mut result = Vec::new();
    result
        .try_reserve_exact(values.len())
        .map_err(|_| ErrorKind::Allocation("saved memory"))?;
    result.extend_from_slice(values);
    Ok(result)
}

impl Memory {
    pub fn snapshot(&self) -> Result<Self, ErrorKind> {
        let mut arrays = std::array::from_fn(|_| Vec::new());
        for (destination, source) in arrays.iter_mut().zip(&self.arrays) {
            *destination = copied(source)?;
        }
        let mut strings = filled(self.strings.len(), Vec::new())?;
        for (destination, source) in strings.iter_mut().zip(&self.strings) {
            *destination = copied(source)?;
        }
        Ok(Self {
            values: copied(&self.values)?,
            aliases: copied(&self.aliases)?,
            arrays,
            strings,
        })
    }
    pub fn write_words_before(&mut self, index: u16, words: &[u16]) -> Result<(), ErrorKind> {
        let (slot, end) = self.address(index)?;
        let array = match slot {
            None => self.values.as_mut_slice(),
            Some(slot) => self.arrays[slot].as_mut_slice(),
        };
        let start = end
            .checked_sub(words.len())
            .ok_or(ErrorKind::Bounds("saved words destination"))?;
        array
            .get_mut(start..end)
            .ok_or(ErrorKind::Bounds("saved words destination"))?
            .copy_from_slice(words);
        Ok(())
    }
    pub fn new() -> Result<Self, ErrorKind> {
        Ok(Self {
            values: filled(VARIABLES, 0)?,
            aliases: filled(VARIABLES, None)?,
            arrays: std::array::from_fn(|_| Vec::new()),
            strings: filled(STRINGS, Vec::new())?,
        })
    }

    fn address(&self, index: u16) -> Result<(Option<usize>, usize), ErrorKind> {
        let index = usize::from(index);
        let alias = self
            .aliases
            .get(index)
            .ok_or(ErrorKind::Bounds("variable index"))?;
        let Some(alias) = alias else {
            return Ok((None, index));
        };
        let array_index = usize::from(alias.array);
        let array = self
            .arrays
            .get(array_index)
            .ok_or(ErrorKind::Bounds("array slot"))?;
        // The native diagnostic path falls back to the original scalar.
        if array.is_empty() {
            return Ok((None, index));
        }
        let base = *self
            .values
            .get(usize::from(alias.base))
            .ok_or(ErrorKind::Bounds("array base variable"))?;
        let element = usize::from(base) + usize::from(alias.offset);
        // Native DC reserves two extra words but normal access permits <= N.
        if element > array.len() - 2 {
            return Ok((None, 0));
        }
        Ok((Some(array_index), element))
    }

    pub fn read(&self, index: u16) -> Result<u16, ErrorKind> {
        let (array, element) = self.address(index)?;
        Ok(match array {
            Some(array) => self.arrays[array][element],
            None => self.values[element],
        })
    }

    /// ZG resolves the descriptor's fixed base, without its dynamic index.
    pub fn increment_base(&mut self, reference: u16, offset: u16) -> Result<(), ErrorKind> {
        let alias = *self
            .aliases
            .get(usize::from(reference))
            .ok_or(ErrorKind::Bounds("image counter reference"))?;
        let (values, base) = match alias {
            Some(alias) if !self.arrays[usize::from(alias.array)].is_empty() => (
                &mut self.arrays[usize::from(alias.array)],
                usize::from(alias.offset),
            ),
            _ => (&mut self.values, usize::from(reference)),
        };
        let at = base
            .checked_add(usize::from(offset))
            .ok_or(ErrorKind::Bounds("image counter"))?;
        let value = values
            .get_mut(at)
            .ok_or(ErrorKind::Bounds("image counter"))?;
        *value = value.wrapping_add(1);
        Ok(())
    }

    pub fn write(&mut self, index: u16, value: u16) -> Result<(), ErrorKind> {
        let (array, element) = self.address(index)?;
        match array {
            Some(array) => self.arrays[array][element] = value,
            None => self.values[element] = value,
        }
        Ok(())
    }

    pub fn words(&self, index: u16, count: usize) -> Result<&[u16], ErrorKind> {
        let (array, start) = self.address(index)?;
        let values = array.map_or(self.values.as_slice(), |slot| self.arrays[slot].as_slice());
        start
            .checked_add(count)
            .and_then(|end| values.get(start..end))
            .ok_or(ErrorKind::Bounds("variable span"))
    }

    pub fn write_words(&mut self, index: u16, words: &[u16]) -> Result<(), ErrorKind> {
        let (array, start) = self.address(index)?;
        let values = match array {
            Some(slot) => self.arrays[slot].as_mut_slice(),
            None => self.values.as_mut_slice(),
        };
        let end = start
            .checked_add(words.len())
            .ok_or(ErrorKind::Bounds("variable span"))?;
        values
            .get_mut(start..end)
            .ok_or(ErrorKind::Bounds("variable span"))?
            .copy_from_slice(words);
        Ok(())
    }

    pub fn allocate(&mut self, slot: u16, count: u16) -> Result<(), ErrorKind> {
        let array = self
            .arrays
            .get_mut(usize::from(slot))
            .ok_or(ErrorKind::Bounds("array slot"))?;
        *array = if count == 0 {
            Vec::new()
        } else {
            filled(usize::from(count) + 2, 0)?
        };
        Ok(())
    }

    pub fn fill(&mut self, variable: u16, count: u16, value: u16) -> Result<(), ErrorKind> {
        let alias = self
            .aliases
            .get(usize::from(variable))
            .and_then(|alias| *alias)
            .ok_or(ErrorKind::Bounds("DF requires an array reference"))?;
        let start = usize::from(alias.offset);
        let end = start + usize::from(count);
        self.arrays
            .get_mut(usize::from(alias.array))
            .and_then(|array| array.get_mut(start..end))
            .ok_or(ErrorKind::Bounds("array fill range"))?
            .fill(value);
        Ok(())
    }

    pub fn string(&self, slot: u16) -> Result<&[u8], ErrorKind> {
        slot.checked_sub(1)
            .and_then(|slot| self.strings.get(usize::from(slot)))
            .map(Vec::as_slice)
            .ok_or(ErrorKind::Bounds("string slot"))
    }

    pub fn set_string(&mut self, slot: u16, bytes: &[u8]) -> Result<(), ErrorKind> {
        if bytes.len() >= STRING_BYTES {
            return Err(ErrorKind::Bounds("string exceeds its slot"));
        }
        let destination = slot
            .checked_sub(1)
            .and_then(|slot| self.strings.get_mut(usize::from(slot)))
            .ok_or(ErrorKind::Bounds("string slot"))?;
        destination.clear();
        destination
            .try_reserve_exact(bytes.len())
            .map_err(|_| ErrorKind::Allocation("string slot"))?;
        destination.extend_from_slice(bytes);
        Ok(())
    }

    pub fn copy_string(&mut self, destination: u16, source: u16) -> Result<(), ErrorKind> {
        let mut bytes = [0; STRING_BYTES];
        let source = self.string(source)?;
        let length = source.len();
        bytes[..length].copy_from_slice(source);
        self.set_string(destination, &bytes[..length])
    }
}

#[cfg(test)]
mod image_counter_tests {
    use super::*;
    #[test]
    fn image_counter_uses_fixed_alias_offset_not_dynamic_index_and_wraps() {
        let mut memory = Memory::new().unwrap();
        memory.allocate(1, 10).unwrap();
        memory.aliases[20] = Some(Alias {
            base: 2,
            offset: 3,
            array: 1,
        });
        memory.values[2] = 5;
        memory.arrays[1][5] = u16::MAX;
        memory.increment_base(20, 2).unwrap();
        assert_eq!(memory.arrays[1][5], 0);
        assert_eq!(memory.arrays[1][10], 0);
        assert!(memory.increment_base(20, 20).is_err());
        memory.allocate(1, 0).unwrap();
        memory.increment_base(20, 2).unwrap();
        assert_eq!(memory.values[22], 1);
        assert!(memory.increment_base(8191, 1).is_err());
    }
}
