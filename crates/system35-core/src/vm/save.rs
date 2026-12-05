use super::{ErrorKind, Memory};

pub(super) struct Save {
    pub slot: u16,
    pub memory: Memory,
    pub modified: [u16; 6],
}

pub(super) fn slot(number: u16) -> u16 {
    number.saturating_sub(1).min(25)
}

/// Virtual local time starts on 2000-01-01; a u32 millisecond clock spans 49 days.
pub(super) fn timestamp(ticks: u32) -> [u16; 6] {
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

impl Save {
    pub fn transfer(
        &mut self,
        live: &mut Memory,
        variable: u16,
        count: u16,
        write: bool,
    ) -> Result<bool, ErrorKind> {
        let index = usize::from(variable);
        let alias = *live
            .aliases
            .get(index)
            .ok_or(ErrorKind::Bounds("save variable"))?;
        let (source, destination, source_byte, destination_byte, length): (
            &[u16],
            &mut [u16],
            usize,
            usize,
            usize,
        ) = if let Some(alias) = alias {
            let array = usize::from(alias.array);
            let offset = usize::from(
                *live
                    .values
                    .get(usize::from(alias.base))
                    .ok_or(ErrorKind::Bounds("save array base"))?,
            ) + usize::from(alias.offset);
            let saved = self
                .memory
                .arrays
                .get_mut(array)
                .ok_or(ErrorKind::Bounds("save array"))?;
            if saved.is_empty() {
                return Ok(false);
            }
            let length = saved.len() - 2; // QD serializes N words, excluding DC's two extra words.
            let saved = &mut saved[..length];
            let current = live
                .arrays
                .get_mut(array)
                .ok_or(ErrorKind::Bounds("save array"))?;
            // The native array helpers seek by bytes and transfer count bytes.
            // Their live-memory pointer still uses a word offset.
            if write {
                (
                    current.as_slice(),
                    saved,
                    2 * offset,
                    offset,
                    usize::from(count),
                )
            } else {
                (
                    saved,
                    current.as_mut_slice(),
                    offset,
                    2 * offset,
                    usize::from(count),
                )
            }
        } else if write {
            (
                live.values.as_slice(),
                self.memory.values.as_mut_slice(),
                2 * index,
                2 * index,
                2 * usize::from(count),
            )
        } else {
            (
                self.memory.values.as_slice(),
                live.values.as_mut_slice(),
                2 * index,
                2 * index,
                2 * usize::from(count),
            )
        };
        if source_byte + length > 2 * source.len()
            || destination_byte + length > 2 * destination.len()
        {
            return Err(ErrorKind::Bounds("save word span"));
        }
        for index in 0..length {
            let at = source_byte + index;
            let byte = (source[at / 2] >> (8 * (at % 2))) & 255;
            let at = destination_byte + index;
            let shift = 8 * (at % 2);
            destination[at / 2] = (destination[at / 2] & !(255 << shift)) | (byte << shift);
        }
        Ok(length != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::memory::Alias;

    #[test]
    fn array_transfers_keep_native_byte_units_and_partial_words() {
        let mut live = Memory::new().unwrap();
        live.allocate(1, 4).unwrap();
        live.arrays[1][..4].copy_from_slice(&[0x1122, 0x3344, 0x5566, 0x7788]);
        live.aliases[2] = Some(Alias {
            base: 1,
            offset: 1,
            array: 1,
        });
        let mut saved = Save {
            slot: 0,
            memory: live.snapshot().unwrap(),
            modified: timestamp(0),
        };
        live.arrays[1].fill(0xaabb);
        saved.transfer(&mut live, 2, 3, false).unwrap();
        assert_eq!(&live.arrays[1][..4], &[0xaabb, 0x4411, 0xaa33, 0xaabb]);
        live.arrays[1][1] = 0x99ee;
        saved.transfer(&mut live, 2, 1, true).unwrap();
        assert_eq!(&saved.memory.arrays[1][..2], &[0xee22, 0x3344]);
        assert!(matches!(
            saved.transfer(&mut live, 2, 20, true),
            Err(ErrorKind::Bounds("save word span"))
        ));
    }

    #[test]
    fn saved_arrays_end_after_n_words_without_dc_padding() {
        let mut live = Memory::new().unwrap();
        live.allocate(1, 4).unwrap();
        live.aliases[2] = Some(Alias {
            base: 1,
            offset: 1,
            array: 1,
        });
        let mut saved = Save {
            slot: 0,
            memory: live.snapshot().unwrap(),
            modified: timestamp(0),
        };
        // The file side seeks one byte into the 8-byte array record.
        assert!(saved.transfer(&mut live, 2, 7, true).unwrap());
        assert!(saved.transfer(&mut live, 2, 7, false).unwrap());
        for write in [true, false] {
            assert!(matches!(
                saved.transfer(&mut live, 2, 8, write),
                Err(ErrorKind::Bounds("save word span"))
            ));
        }
    }

    #[test]
    fn absent_saved_arrays_leave_live_words_untouched() {
        let mut live = Memory::new().unwrap();
        let mut saved = Save {
            slot: 0,
            memory: live.snapshot().unwrap(),
            modified: timestamp(0),
        };
        live.allocate(1, 4).unwrap();
        live.arrays[1].fill(123);
        live.aliases[2] = Some(Alias {
            base: 1,
            offset: 0,
            array: 1,
        });
        assert!(!saved.transfer(&mut live, 2, 2, false).unwrap());
        assert!(!saved.transfer(&mut live, 2, 2, true).unwrap());
        assert_eq!(live.arrays[1], [123; 6]);
    }
}
