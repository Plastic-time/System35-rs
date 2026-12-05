use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::Path;

use encoding_rs::{Encoding, SHIFT_JIS};
use system35_core::ald::ArchiveSet;
use system35_core::sco::{InstructionKind, Opcode, Page, expand_message};
use system35_core::vm::{DEFAULT_STEP_LIMIT, Event, Host, Vm};

use crate::Result;

struct TextHost {
    ticks: u32,
    random: u32,
}

impl Host for TextHost {
    fn command(&mut self, _: Opcode, _: &[u16], _: Option<&[u8]>) {}
    fn ticks(&self) -> u32 {
        self.ticks
    }
    fn advance(&mut self, milliseconds: u32) {
        self.ticks = self.ticks.wrapping_add(milliseconds);
    }
    fn random(&mut self, upper: u16) -> u16 {
        self.random = (u64::from(self.random) * 16807 % 2147483647) as u32;
        ((f64::from(self.random) * f64::from(upper) / 2147483647.0 + 1.0) as u32) as u16
    }
}

pub fn run(args: &[OsString]) -> Result<()> {
    let Some((directory, args)) = args.split_first() else {
        return Err(crate::USAGE.into());
    };
    let mut encoding = SHIFT_JIS;
    let mut max_lines = usize::MAX;
    let mut step_limit = DEFAULT_STEP_LIMIT;
    let mut trace = false;
    let mut args = args.iter();
    while let Some(option) = args.next() {
        if option == "--trace" {
            trace = true;
            continue;
        }
        let value = args
            .next()
            .and_then(|value| value.to_str())
            .ok_or("run option requires a value")?;
        match option.to_str() {
            Some("--encoding") => {
                encoding =
                    Encoding::for_label(value.as_bytes()).ok_or("unknown display code page")?
            }
            Some("--max-lines") => {
                max_lines = value
                    .parse()
                    .map_err(|_| "--max-lines must be a nonnegative integer")?
            }
            Some("--step-limit") => {
                step_limit = value
                    .parse()
                    .map_err(|_| "--step-limit must be a positive integer")?
            }
            _ => return Err(format!("unknown run option {}", option.to_string_lossy()).into()),
        }
    }
    let mut inputs = Vec::new();
    for entry in fs::read_dir(Path::new(directory))? {
        let entry = entry?;
        let path = entry.path();
        if !entry.file_type()?.is_file()
            || !path
                .extension()
                .is_some_and(|value| value.eq_ignore_ascii_case("ald"))
        {
            continue;
        }
        let Some(stem) = path.file_stem() else {
            continue;
        };
        let bytes = stem.as_encoded_bytes();
        if bytes.len() >= 2
            && bytes[bytes.len() - 2].eq_ignore_ascii_case(&b'S')
            && bytes[bytes.len() - 1].is_ascii_alphabetic()
        {
            inputs.push(path.into_os_string());
        }
    }
    if inputs.is_empty() {
        return Err("no scenario ALD volumes found in the data directory".into());
    }
    inputs.sort();
    let mut archives = crate::input::open_set(&inputs)?;
    let mut vm = Vm::new(step_limit)?;
    let mut host = TextHost {
        ticks: 0,
        random: 1,
    };
    let mut out = BufWriter::new(io::stdout().lock());
    let result = execute(
        &mut archives,
        &mut vm,
        &mut host,
        &mut out,
        encoding,
        max_lines,
        trace,
    );
    let flushed = out.flush();
    report(&vm);
    result?;
    flushed?;
    Ok(())
}

fn execute(
    archives: &mut ArchiveSet<File>,
    vm: &mut Vm,
    host: &mut TextHost,
    out: &mut impl Write,
    encoding: &'static Encoding,
    max_lines: usize,
    trace: bool,
) -> Result<()> {
    let mut lines = 0;
    while lines < max_lines {
        let link = vm.page() as usize;
        let index = archives
            .entries()
            .position(|entry| entry.link.index == link)
            .ok_or_else(|| format!("VM page {link}: missing scenario ALD link"))?;
        let entry = archives.entry(index).ok_or("scenario entry disappeared")?;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(usize::try_from(entry.size)?)?;
        archives.write_entry(index, &mut bytes)?;
        let page = Page::decode(&bytes).map_err(|error| format!("ALD link {link}: {error}"))?;
        if page.header.page_id as usize != link {
            return Err(format!(
                "ALD link {link}: mismatching SCO page ID {}",
                page.header.page_id
            )
            .into());
        }
        while vm.page() == page.header.page_id && lines < max_lines {
            if trace {
                let offset = vm.offset().unwrap_or(page.header.header_size);
                let instruction = page.instructions.at_offset(offset)?;
                let name = match instruction.as_ref().map(|instruction| &instruction.kind) {
                    Some(InstructionKind::Command { opcode, .. }) => opcode.to_string(),
                    Some(InstructionKind::Message { .. }) => "MESSAGE".to_owned(),
                    _ => "INVALID".to_owned(),
                };
                eprintln!("trace\t{}\t{offset:08x}\t{name}", vm.page());
            }
            match vm.step(&page, host)? {
                Event::Continue => {}
                Event::Halt => return Ok(()),
                Event::Message { bytes, .. } => {
                    let bytes = expand_message(&bytes);
                    let (text, _) = encoding.decode_without_bom_handling(&bytes);
                    writeln!(out, "{text}")?;
                    lines += 1;
                }
            }
        }
    }
    Ok(())
}

fn report(vm: &Vm) {
    let coverage = vm.coverage();
    eprintln!(
        "coverage: instructions={} distinct-commands={}",
        coverage.instructions,
        coverage.commands.len()
    );
    for command in &coverage.commands {
        if command.stubbed != 0 || command.unimplemented != 0 {
            eprintln!(
                "coverage: {} executed={} stubbed={} unimplemented={}",
                command.opcode, command.executed, command.stubbed, command.unimplemented
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_random_uses_the_native_recurrence_and_one_based_result() {
        let mut host = TextHost {
            ticks: 0,
            random: 1,
        };
        let values: Vec<_> = (0..5).map(|_| host.random(100)).collect();
        assert_eq!(values, [1, 14, 76, 46, 54]);
        assert_eq!(host.random(0), 1);
    }
}
