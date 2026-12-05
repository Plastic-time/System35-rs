use std::ffi::OsString;
use std::io::{self, BufWriter, Write};

use encoding_rs::{Encoding, SHIFT_JIS};
use system35_core::sco::{InstructionKind, Operand, Page, expand_message};

use crate::{Result, input};

pub fn run(args: &[OsString], text_only: bool) -> Result<()> {
    let mut files = Vec::new();
    let mut name = None;
    let mut link = None;
    let mut encoding = SHIFT_JIS;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "--name" || arg == "--link" || arg == "--encoding" {
            index += 1;
            let value = args
                .get(index)
                .and_then(|v| v.to_str())
                .ok_or("option requires a Unicode value")?;
            if arg == "--name" {
                if name.replace(value).is_some() {
                    return Err("repeated --name".into());
                }
            } else if arg == "--link" {
                let value = value
                    .parse::<usize>()
                    .map_err(|_| "--link must be a nonnegative integer")?;
                if link.replace(value).is_some() {
                    return Err("repeated --link".into());
                }
            } else {
                encoding =
                    Encoding::for_label(value.as_bytes()).ok_or("unknown display code page")?;
            }
        } else if arg.to_string_lossy().starts_with("--") {
            return Err(format!("unknown option {}", arg.to_string_lossy()).into());
        } else {
            files.push(arg.clone());
        }
        index += 1;
    }
    if files.is_empty()
        || (name.is_some() && link.is_some())
        || (text_only && (name.is_some() || link.is_some()))
    {
        return Err(crate::USAGE.into());
    }
    let mut archives = input::open_set(&files)?;
    let mut selected = Vec::new();
    for (index, entry) in archives.entries().enumerate() {
        let matches = if let Some(name) = name {
            SHIFT_JIS
                .decode_without_bom_handling_and_without_replacement(entry.raw_name())
                .is_some_and(|actual| actual == name)
        } else if let Some(link) = link {
            entry.link.index == link
        } else {
            true
        };
        if matches {
            selected.push(index);
        }
    }
    if selected.is_empty() {
        return Err("no matching SCO page".into());
    }
    if (name.is_some() || link.is_some()) && selected.len() != 1 {
        return Err("more than one matching SCO page; use --link".into());
    }
    let mut out = BufWriter::new(io::stdout().lock());
    for index in selected {
        let entry = archives.entry(index).ok_or("entry disappeared")?;
        let context = format!("ALD link {}", entry.link.index);
        let length = usize::try_from(entry.size).map_err(|_| "SCO entry exceeds address space")?;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(length)?;
        archives.write_entry(index, &mut bytes)?;
        let page = Page::decode(&bytes).map_err(|error| format!("{context}: {error}"))?;
        if text_only {
            text(&page, encoding, &mut out)?;
        } else {
            disassemble(&page, encoding, &mut out)?;
        }
    }
    out.flush()?;
    Ok(())
}

fn hex(bytes: &[u8], out: &mut impl Write) -> io::Result<()> {
    for byte in bytes {
        write!(out, "{byte:02x}")?;
    }
    Ok(())
}

fn string(text: &str, out: &mut impl Write) -> io::Result<()> {
    out.write_all(b"\"")?;
    for c in text.chars() {
        match c {
            '"' => out.write_all(b"\\\"")?,
            '\\' => out.write_all(b"\\\\")?,
            c if c <= '\u{1f}' => write!(out, "\\u{:04x}", c as u32)?,
            c => write!(out, "{c}")?,
        }
    }
    out.write_all(b"\"")
}

fn decoded(bytes: &[u8], encoding: &'static Encoding, out: &mut impl Write) -> io::Result<()> {
    let (text, _) = encoding.decode_without_bom_handling(bytes);
    string(&text, out)
}

pub fn disassemble(
    page: &Page<'_>,
    encoding: &'static Encoding,
    out: &mut impl Write,
) -> io::Result<()> {
    write!(
        out,
        "; page={} magic=S350 header={} size={} source=",
        page.header.page_id, page.header.header_size, page.header.file_size
    )?;
    decoded(page.header.name, encoding, out)?;
    writeln!(out, " code-page={}", encoding.name())?;
    for instruction in page.instructions.iter() {
        let instruction = instruction.map_err(io::Error::other)?;
        write!(out, "{:08x}\t", instruction.offset)?;
        match &instruction.kind {
            InstructionKind::Command { opcode, operands } => {
                write!(out, "{opcode}\t")?;
                for (i, operand) in operands.iter().enumerate() {
                    if i != 0 {
                        out.write_all(b", ")?;
                    }
                    match operand {
                        Operand::Byte(value) => write!(out, "u8:{value}")?,
                        Operand::Target(value) => write!(out, "@{value:08x}")?,
                        Operand::Expression(expr) => write!(out, "{expr}")?,
                        Operand::Variable(var) => {
                            write!(
                                out,
                                "{}(v{},{},high-bit={}",
                                if var.suffix.is_some() { "R" } else { "V" },
                                var.index,
                                if var.wide { "word" } else { "byte" },
                                u8::from(var.high_bit)
                            )?;
                            if let Some(suffix) = var.suffix {
                                write!(out, ",suffix={suffix:02x}")?;
                            }
                            out.write_all(b")")?;
                        }
                        Operand::String(bytes) => decoded(bytes, encoding, out)?,
                    }
                }
                if opcode.is_native_default() {
                    out.write_all(b" native-default")?;
                }
            }
            InstructionKind::Message { bytes, choice } => {
                out.write_all(if *choice { b"CHOICE\t" } else { b"MESSAGE\t" })?;
                decoded(&expand_message(bytes), encoding, out)?;
            }
            InstructionKind::Data { bytes } => {
                write!(out, "DATA\t{} bytes", bytes.len())?;
            }
            InstructionKind::DataTable { targets } => {
                out.write_all(b"TABLE\t")?;
                for (i, target) in targets.iter().enumerate() {
                    if i != 0 {
                        out.write_all(b", ")?;
                    }
                    write!(out, "@{target:08x}")?;
                }
            }
        }
        if !instruction.unread.is_empty() {
            out.write_all(b" unread:")?;
            for byte in instruction.unread {
                write!(out, " {byte:02x}")?;
            }
        }
        out.write_all(b"\t")?;
        hex(instruction.raw, out)?;
        out.write_all(b"\n")?;
    }
    Ok(())
}

pub fn text(page: &Page<'_>, encoding: &'static Encoding, out: &mut impl Write) -> io::Result<()> {
    let mut index = 0;
    while let Some(instruction) = page.instructions.get(index).map_err(io::Error::other)? {
        if let InstructionKind::Message { bytes, choice } = instruction.kind {
            let mut raw = bytes.to_vec();
            // Labels may divide a run into multiple disassembly records.
            while let Some(next) = page.instructions.get(index + 1).map_err(io::Error::other)? {
                if let InstructionKind::Message {
                    bytes,
                    choice: next_choice,
                } = next.kind
                {
                    if next_choice != choice {
                        break;
                    }
                    raw.extend_from_slice(bytes);
                    index += 1;
                } else {
                    break;
                }
            }
            write!(
                out,
                "{}\t{:08x}\t{}\t",
                page.header.page_id,
                instruction.offset,
                if choice { "choice" } else { "text" }
            )?;
            decoded(&expand_message(&raw), encoding, out)?;
            out.write_all(b"\t")?;
            hex(&raw, out)?;
            out.write_all(b"\n")?;
        }
        index += 1;
    }
    Ok(())
}
