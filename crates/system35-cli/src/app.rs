// Shared by the console tools (main.rs) and the player executable (gui.rs).

use std::error::Error;
use std::ffi::{OsStr, OsString};
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::process::ExitCode;

use encoding_rs::SHIFT_JIS;

mod audio;
mod extract;
mod files;
mod input;
#[cfg(feature = "desktop")]
mod play;
mod render;
mod runner;
#[cfg(any(feature = "desktop", test))]
mod saves;
mod scenario;
#[cfg(any(feature = "desktop", test))]
mod startup;

use input::open_set;

const USAGE: &str = "\
usage: system35 ald list <file.ald>...
       system35 ald extract <file.ald>... <out-dir> [--name <entry> | --link <index>]
       system35 sco disasm <file.ald>... [--name <page> | --link <index>] [--encoding <code-page>]
       system35 sco text <file.ald>... [--encoding <code-page>]
       system35 run <game> [--choices 1,2,1] [--max-lines N] [--trace]
                    [--seed N] [--clock-baseline N] [--step-limit N] [--encoding <code-page>]
                    [--desktop W,H,BPP] [--input <file>] [--music <cue-or-directory>]
       system35 render <game> --at title|message:N|choice:N|pc:P:0xOFFSET[:VISIT]
                       --out <file.png> [--input <file>] [--choices 1,2,1] [--font <face>]
                       [--highlight N] [--trace] [--music <cue-or-directory>]
                       [--seed N] [--clock-baseline N] [--step-limit N]
       system35 play <game> [--font <face>] [--seed N] [--input <file>]
                     [--clock-baseline N] [--step-limit N] [--runtime <SYSTEM35.EXE>] [--trace]
                     [--music <cue-or-directory>] [--save-dir <directory>]
                     [--at title|message:N|choice:N|pc:P:0xOFFSET[:VISIT] --out <file.png>]

<game> is a game folder, a folder with GAMEDATA, or a CUE sheet with the game's
data track. With no arguments, start play in the current game or beside the
executable.
Supply all volumes referenced by a set (for example GA and GB).
Volume slots come from the final filename letter: A=1, B=2, ..., Z=26.
List columns: link (zero-based), volume, name (Shift-JIS), size, offset,
              header size, timestamp (raw Windows FILETIME).";

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Clone, Copy)]
enum Selection<'a> {
    Name(&'a OsStr),
    Link(usize),
}

fn main() -> ExitCode {
    #[cfg(feature = "desktop")]
    let terminal = system35_desktop::attach_terminal();
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if args == ["--help"] || args == ["ald", "--help"] || args == ["sco", "--help"] {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let result = match args.as_slice() {
        #[cfg(feature = "desktop")]
        [] => (|| {
            let directory =
                startup::data_directory(&std::env::current_dir()?, &std::env::current_exe()?)?;
            let arguments = vec![directory.into_os_string()];
            #[cfg(feature = "testing")]
            let arguments = {
                let mut arguments = arguments;
                if let Some(extra) = std::env::var_os("SYSTEM35_TEST_PLAY_OPTIONS") {
                    let extra = extra.to_str().ok_or("test play options must be Unicode")?;
                    if extra.len() > 16384 {
                        return Err("test play options exceed 16 KiB".into());
                    }
                    arguments.extend(extra.lines().map(OsString::from));
                }
                arguments
            };
            play::run(&arguments)
        })(),
        [command, inputs @ ..] if command == "run" => runner::run(inputs),
        [command, inputs @ ..] if command == "render" => render::run(inputs),
        #[cfg(feature = "desktop")]
        [command, inputs @ ..] if command == "play" => play::run(inputs),
        #[cfg(not(feature = "desktop"))]
        [command, ..] if command == "play" => {
            Err("this build omits desktop presentation; enable the desktop feature".into())
        }
        [group, command, inputs @ ..]
            if group == "ald" && command == "list" && !inputs.is_empty() =>
        {
            list(inputs).map(|()| 0)
        }
        [group, command, inputs @ ..] if group == "ald" && command == "extract" => {
            extract_args(inputs).map(|()| 0)
        }
        [group, command, inputs @ ..]
            if group == "sco" && (command == "disasm" || command == "text") =>
        {
            scenario::run(inputs, command == "text").map(|()| 0)
        }
        _ => {
            eprintln!("{USAGE}");
            #[cfg(feature = "desktop")]
            if !terminal {
                let _ = system35_desktop::show_error(USAGE);
            }
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(code) => ExitCode::from(code),
        Err(error)
            if error
                .downcast_ref::<io::Error>()
                .is_some_and(|error| error.kind() == io::ErrorKind::BrokenPipe) =>
        {
            ExitCode::SUCCESS
        }
        Err(error) => {
            let message = format!("system35: {error}");
            eprintln!("{message}");
            #[cfg(feature = "desktop")]
            if !terminal {
                let _ = system35_desktop::show_error(&message);
            }
            ExitCode::FAILURE
        }
    }
}

fn extract_args(args: &[OsString]) -> Result<()> {
    let (positional, selection) = match args {
        [files @ .., flag, name] if flag == "--name" => (files, Some(Selection::Name(name))),
        [files @ .., flag, index] if flag == "--link" => {
            let index = index
                .to_str()
                .and_then(|s| s.parse::<usize>().ok())
                .ok_or("--link must be a nonnegative integer")?;
            (files, Some(Selection::Link(index)))
        }
        _ => (args, None),
    };
    let Some((output, inputs)) = positional
        .split_last()
        .filter(|(_, files)| !files.is_empty())
    else {
        return Err(USAGE.into());
    };
    if positional
        .iter()
        .any(|arg| arg.to_string_lossy().starts_with("--"))
    {
        return Err(USAGE.into());
    }
    let mut archives = open_set(inputs)?;
    extract::extract(&mut archives, Path::new(output), selection)
}

fn list(inputs: &[OsString]) -> Result<()> {
    let archives = open_set(inputs)?;
    let mut out = BufWriter::new(io::stdout().lock());
    for entry in archives.entries() {
        write!(out, "{}\t{}\t", entry.link.index, entry.link.volume)?;
        let (name, _) = SHIFT_JIS.decode_without_bom_handling(entry.raw_name());
        for character in name.chars() {
            if character.is_control() {
                write!(out, "{}", character.escape_default())?;
            } else {
                write!(out, "{character}")?;
            }
        }
        writeln!(
            out,
            "\t{}\t{}\t{}\t{}",
            entry.size, entry.offset, entry.header_size, entry.timestamp
        )?;
    }
    out.flush()?;
    Ok(())
}
