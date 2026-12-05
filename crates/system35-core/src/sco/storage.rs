use super::{Cursor, Error, ErrorKind, InstructionKind, Operand, read_command, reserve};

pub(super) const COMMAND: u32 = 0;
pub(super) const MESSAGE: u32 = 1;
pub(super) const DATA: u32 = 2;
pub(super) const TABLE: u32 = 3;
pub(super) const CHOICE: u32 = 4;

/// A retained record is a span and parser-state flags, without owned operands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Instruction {
    pub(super) offset: u32,
    pub(super) flags: u32,
}

impl Instruction {
    pub(super) fn class(self) -> u32 {
        self.flags & 3
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn retained_records_fit_in_sixteen_bytes() {
        assert!(
            std::mem::size_of::<super::Instruction>() <= 16,
            "each retained record must be compact, without per-record Vecs or slices"
        );
    }
}

/// An on-demand editable view. Raw bytes always refer to the original input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstructionModel<'a> {
    pub offset: u32,
    pub kind: InstructionKind<'a>,
    pub raw: &'a [u8],
    /// Encoded bytes not consumed by the native handler (observed ZZ0 only).
    pub unread: &'a [u8],
}

/// Compact records borrow the source. Only explicitly edited models persist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instructions<'a> {
    pub(super) source: &'a [u8],
    pub(super) page: Option<u32>,
    pub(super) records: Vec<Instruction>,
    pub(super) edits: Vec<(usize, InstructionModel<'a>)>,
}

impl<'a> Instructions<'a> {
    pub(super) fn new(c: &Cursor<'a>) -> Self {
        Self {
            source: c.bytes,
            page: c.page,
            records: Vec::new(),
            edits: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Materialize one record with fallible, page-bounded operand allocation.
    pub fn get(&self, index: usize) -> Result<Option<InstructionModel<'a>>, Error> {
        self.records
            .get(index)
            .map(|&record| self.materialize(index, record))
            .transpose()
    }

    /// Look up an instruction boundary without scanning or retaining its model.
    pub fn at_offset(&self, offset: u32) -> Result<Option<InstructionModel<'a>>, Error> {
        self.records
            .binary_search_by_key(&offset, |record| record.offset)
            .ok()
            .map(|index| self.materialize(index, self.records[index]))
            .transpose()
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = Result<InstructionModel<'a>, Error>> + '_ {
        self.records
            .iter()
            .enumerate()
            .map(|(index, &record)| self.materialize(index, record))
    }

    /// Store a single editable model, without populating a full-page view cache.
    pub fn edit(
        &mut self,
        index: usize,
        edit: impl FnOnce(&mut InstructionModel<'a>),
    ) -> Result<(), Error> {
        if let Some((_, model)) = self
            .edits
            .binary_search_by_key(&index, |(at, _)| *at)
            .ok()
            .map(|position| &mut self.edits[position])
        {
            edit(model);
            return Ok(());
        }
        let mut model = self.get(index)?.ok_or(Error {
            page: self.page,
            offset: self.source.len(),
            kind: ErrorKind::InvalidModel("instruction index outside page"),
        })?;
        let c = Cursor {
            bytes: self.source,
            pos: model.offset as usize,
            page: self.page,
        };
        reserve(
            &mut self.edits,
            1,
            self.records.len(),
            &c,
            "edited instructions",
        )?;
        edit(&mut model);
        let position = self
            .edits
            .binary_search_by_key(&index, |(at, _)| *at)
            .unwrap_err();
        self.edits.insert(position, (index, model));
        Ok(())
    }

    pub(super) fn push(&mut self, record: Instruction, c: &Cursor<'_>) -> Result<(), Error> {
        // Every decoded record consumes at least one actual body byte.
        reserve(
            &mut self.records,
            1,
            self.source.len() - 32,
            c,
            "instruction records",
        )?;
        self.records.push(record);
        Ok(())
    }

    fn materialize(
        &self,
        index: usize,
        record: Instruction,
    ) -> Result<InstructionModel<'a>, Error> {
        let start = record.offset as usize;
        let end = self
            .records
            .get(index + 1)
            .map_or(self.source.len(), |next| next.offset as usize);
        let mut c = Cursor {
            bytes: self.source,
            pos: start,
            page: self.page,
        };
        if let Some((_, model)) = self
            .edits
            .binary_search_by_key(&index, |(at, _)| *at)
            .ok()
            .map(|position| &self.edits[position])
        {
            return copy_model(model, &c);
        }
        let mut unread = &self.source[start..start];
        let kind = match record.class() {
            COMMAND => read_command(&mut c, &mut (record.flags & CHOICE != 0), &mut unread, None)?,
            MESSAGE => InstructionKind::Message {
                bytes: &self.source[start..end],
                choice: record.flags & CHOICE != 0,
            },
            DATA => InstructionKind::Data {
                bytes: &self.source[start..end],
            },
            _ => {
                let mut targets = Vec::new();
                reserve(
                    &mut targets,
                    (end - start) / 4,
                    (end - start) / 4,
                    &c,
                    "table targets",
                )?;
                while c.pos < end {
                    targets.push(c.dword()?);
                }
                InstructionKind::DataTable { targets }
            }
        };
        Ok(InstructionModel {
            offset: record.offset,
            kind,
            raw: &self.source[start..end],
            unread,
        })
    }
}

fn copy_model<'a>(
    model: &InstructionModel<'a>,
    c: &Cursor<'_>,
) -> Result<InstructionModel<'a>, Error> {
    let kind = match &model.kind {
        InstructionKind::Command { opcode, operands } => {
            let mut copied = Vec::new();
            reserve(
                &mut copied,
                operands.len(),
                c.bytes.len(),
                c,
                "edited operands",
            )?;
            for operand in operands {
                copied.push(match operand {
                    Operand::Expression(expr) => {
                        let mut tokens = Vec::new();
                        reserve(
                            &mut tokens,
                            expr.tokens.len(),
                            c.bytes.len(),
                            c,
                            "edited expression tokens",
                        )?;
                        tokens.extend_from_slice(&expr.tokens);
                        Operand::Expression(super::Expression { tokens })
                    }
                    other => other.clone(),
                });
            }
            InstructionKind::Command {
                opcode: *opcode,
                operands: copied,
            }
        }
        InstructionKind::DataTable { targets } => {
            let mut copied = Vec::new();
            reserve(
                &mut copied,
                targets.len(),
                c.bytes.len(),
                c,
                "edited table targets",
            )?;
            copied.extend_from_slice(targets);
            InstructionKind::DataTable { targets: copied }
        }
        other => other.clone(),
    };
    Ok(InstructionModel {
        offset: model.offset,
        kind,
        raw: model.raw,
        unread: model.unread,
    })
}
