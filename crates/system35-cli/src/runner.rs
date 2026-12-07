use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead, BufWriter, Write};
use std::path::Path;

use encoding_rs::{Encoding, SHIFT_JIS};
use system35_core::ald::ArchiveSet;
use system35_core::sco::{ExecutablePage, Opcode, expand_message};
use system35_core::vm::{DEFAULT_STEP_LIMIT, ErrorKind, Event, Host, Location, TraceKind, Vm};

use crate::Result;

#[derive(Default)]
struct InputMap {
    pointers: Vec<(Location, [u16; 3])>,
    timers: Vec<(Location, u16)>,
}

pub(super) struct TextHost {
    ticks: u32,
    random: u32,
    seed: u32,
    baseline: u32,
    display: [u16; 3],
    input: InputMap,
    pub(super) audio: Option<crate::audio::Assets>,
}

impl TextHost {
    pub(super) fn new(seed: u32, baseline: u32) -> Self {
        Self {
            ticks: baseline,
            random: seed,
            seed,
            baseline,
            display: [640, 480, 32],
            input: InputMap::default(),
            audio: None,
        }
    }

    pub(super) fn load_input(&mut self, path: &std::ffi::OsStr) -> Result<()> {
        self.input = parse_input(&fs::read_to_string(path)?)?;
        Ok(())
    }

    pub(super) fn pointer_override(&self, location: Location) -> Option<[u16; 3]> {
        self.input
            .pointers
            .iter()
            .find(|(at, _)| *at == location)
            .map(|(_, value)| *value)
    }
}

impl Host for TextHost {
    fn audio_source(
        &mut self,
        source: system35_core::vm::audio::Source,
    ) -> std::result::Result<Option<system35_core::vm::audio::SourceInfo>, ErrorKind> {
        let Some(audio) = &mut self.audio else {
            return Ok(None);
        };
        audio.source(source).map_err(|error| {
            eprintln!("audio: {error}");
            ErrorKind::HostUnavailable("audio source")
        })
    }
    fn audio_trace(&mut self, trace: &system35_core::vm::audio::Trace) {
        if let Some(audio) = &mut self.audio {
            audio.event(trace);
        }
    }
    fn timer(&mut self, location: Location, elapsed: u16) -> u16 {
        self.input
            .timers
            .iter()
            .find(|(at, _)| *at == location)
            .map_or(elapsed, |(_, value)| *value)
    }
    fn key(&mut self, mode: u16) -> std::result::Result<u16, system35_core::vm::ErrorKind> {
        Ok(if mode <= 1 { 16 } else { 0 })
    }
    fn command(&mut self, _: Opcode, _: &[u16], _: Option<&[u8]>) {}
    fn ticks(&self) -> u32 {
        self.ticks
    }
    fn advance(&mut self, milliseconds: u32) {
        self.ticks = self.ticks.wrapping_add(milliseconds);
    }
    fn random(&mut self, upper: u16) -> u16 {
        let state = self.random as i32;
        let difference = (state % 127773)
            .wrapping_mul(16807)
            .wrapping_sub((state / 127773).wrapping_mul(2836));
        self.random = if difference > 0 {
            difference as u32
        } else {
            difference.wrapping_add(2147483647) as u32
        };
        ((f64::from(self.random) * f64::from(upper) / 2147483647.0 + 1.0) as u32) as u16
    }
    fn desktop(&mut self) -> std::result::Result<[u16; 3], system35_core::vm::ErrorKind> {
        Ok(self.display)
    }
    fn pointer(
        &mut self,
        location: Location,
    ) -> std::result::Result<[u16; 3], system35_core::vm::ErrorKind> {
        self.pointer_override(location)
            .ok_or(system35_core::vm::ErrorKind::HostUnavailable(
                "pointer input",
            ))
    }
}

fn parse_input(source: &str) -> Result<InputMap> {
    let mut entries = InputMap::default();
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    for (number, line) in source.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let invalid = || {
            format!(
                "input line {}: expected page:0xoffset x,y,buttons",
                number + 1
            )
        };
        let mut fields = line.split_whitespace();
        let (page, offset) = fields
            .next()
            .and_then(|value| value.split_once(':'))
            .ok_or_else(invalid)?;
        let location = Location {
            page: page.parse().map_err(|_| invalid())?,
            offset: u32::from_str_radix(offset.strip_prefix("0x").ok_or_else(invalid)?, 16)
                .map_err(|_| invalid())?,
        };
        let value = fields.next().ok_or_else(invalid)?;
        if fields.next().is_some()
            || entries.pointers.iter().any(|(at, _)| *at == location)
            || entries.timers.iter().any(|(at, _)| *at == location)
        {
            return Err(invalid().into());
        }
        if let Some(value) = value.strip_prefix("timer=") {
            entries
                .timers
                .push((location, value.parse().map_err(|_| invalid())?));
            continue;
        }
        let values = value
            .split(',')
            .map(str::parse::<u16>)
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|_| invalid())?;
        let values: [u16; 3] = values.try_into().map_err(|_| invalid())?;
        entries.pointers.push((location, values));
    }
    Ok(entries)
}

pub fn run(args: &[OsString]) -> Result<u8> {
    let Some((directory, args)) = args.split_first() else {
        return Err(crate::USAGE.into());
    };
    let mut encoding = SHIFT_JIS;
    let mut max_lines = usize::MAX;
    let mut step_limit = DEFAULT_STEP_LIMIT;
    let mut trace = false;
    let mut seed = 1;
    let mut baseline = 0;
    let mut display = None;
    let mut input = None;
    let mut choices = None;
    let mut music = None;
    let mut args = args.iter();
    while let Some(option) = args.next() {
        if option == "--trace" {
            trace = true;
            continue;
        }
        if option == "--input" {
            let path = args.next().ok_or("--input requires a file")?;
            if input
                .replace(parse_input(&fs::read_to_string(path)?)?)
                .is_some()
            {
                return Err("repeated --input".into());
            }
            continue;
        }
        if option == "--music" {
            if music
                .replace(args.next().ok_or("--music requires a path")?)
                .is_some()
            {
                return Err("repeated --music".into());
            }
            continue;
        }
        let value = args
            .next()
            .and_then(|value| value.to_str())
            .ok_or("run option requires a value")?;
        match option.to_str() {
            Some("--desktop") => {
                let values = value
                    .split(',')
                    .map(str::parse::<u16>)
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(|_| "--desktop requires positive W,H,BPP words")?;
                let values: [u16; 3] = values
                    .try_into()
                    .map_err(|_| "--desktop requires W,H,BPP")?;
                if values.contains(&0) {
                    return Err("--desktop requires positive W,H,BPP words".into());
                }
                if display.replace(values).is_some() {
                    return Err("repeated --desktop".into());
                }
            }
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
            Some("--seed") => seed = value.parse().map_err(|_| "--seed must be a u32 integer")?,
            Some("--clock-baseline") => {
                baseline = value
                    .parse()
                    .map_err(|_| "--clock-baseline must be a u32 integer")?
            }
            Some("--choices") => {
                let answers = value
                    .split(',')
                    .map(|number| {
                        if number == "cancel" {
                            return Ok(0);
                        }
                        number
                            .parse::<usize>()
                            .ok()
                            .filter(|&number| number != 0)
                            .ok_or("--choices requires positive numbers or cancel")
                    })
                    .collect::<std::result::Result<VecDeque<_>, _>>()?;
                if choices.replace(answers).is_some() {
                    return Err("repeated --choices".into());
                }
            }
            _ => return Err(format!("unknown run option {}", option.to_string_lossy()).into()),
        }
    }
    let files = crate::files::GameFiles::open(Path::new(directory))?;
    let mut archives = crate::input::game_set(&files, b'S')?;
    let mut vm = Vm::new(step_limit)?;
    let mut host = TextHost::new(seed, baseline);
    host.audio = Some(crate::audio::Assets::open(
        &files,
        music.map(Path::new),
        trace,
    )?);
    if let Some(display) = display {
        host.display = display;
    }
    host.input = input.unwrap_or_default();
    let mut out = BufWriter::new(io::stdout().lock());
    let result = execute(
        &mut archives,
        &mut vm,
        &mut host,
        &mut out,
        RunOptions {
            encoding,
            max_lines,
            trace,
            choices,
        },
    );
    let flushed = out.flush();
    report(&vm, &host);
    let code = result?;
    flushed?;
    Ok(code)
}

struct RunOptions {
    encoding: &'static Encoding,
    max_lines: usize,
    trace: bool,
    choices: Option<VecDeque<usize>>,
}

fn execute(
    archives: &mut ArchiveSet<crate::files::GameFile>,
    vm: &mut Vm,
    host: &mut TextHost,
    out: &mut impl Write,
    options: RunOptions,
) -> Result<u8> {
    let RunOptions {
        encoding,
        max_lines,
        trace,
        mut choices,
    } = options;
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
        let page =
            ExecutablePage::decode(&bytes).map_err(|error| format!("ALD link {link}: {error}"))?;
        if page.header.page_id as usize != link {
            return Err(format!(
                "ALD link {link}: mismatching SCO page ID {}",
                page.header.page_id
            )
            .into());
        }
        while vm.page() == page.header.page_id && lines < max_lines {
            let event = vm.step(&page, host);
            if trace && let Some(instruction) = vm.last_instruction() {
                let name = match instruction.kind {
                    TraceKind::Command(opcode) => opcode.to_string(),
                    TraceKind::Message => "MESSAGE".to_owned(),
                };
                eprintln!(
                    "trace\t{}\t{:08x}\t{name}",
                    instruction.location.page, instruction.location.offset
                );
            }
            let event = match event {
                Err(error) if error.kind == ErrorKind::HostUnavailable("pointer input") => {
                    return Err(format!(
                        "{error}; add a line \"{}:0x{:x} x,y,buttons\" to an --input file",
                        error.location.page, error.location.offset
                    )
                    .into());
                }
                event => event?,
            };
            match event {
                Event::Continue => {}
                Event::Halt => return Ok(0),
                Event::Message {
                    location,
                    bytes,
                    compact,
                } => {
                    if trace {
                        let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
                        eprintln!("message\t{}\t{:08x}\t{hex}", location.page, location.offset);
                    }
                    let bytes = if compact {
                        expand_message(&bytes)
                    } else {
                        bytes
                    };
                    let (text, _) = encoding.decode_without_bom_handling(&bytes);
                    writeln!(out, "{text}")?;
                    lines += 1;
                }
                Event::Draw(draw) => {
                    if trace {
                        let raw: String = draw
                            .bytes
                            .iter()
                            .map(|byte| format!("{byte:02x}"))
                            .collect();
                        let bytes = if draw.compact {
                            expand_message(&draw.bytes)
                        } else {
                            draw.bytes
                        };
                        let (text, _) = encoding.decode_without_bom_handling(&bytes);
                        eprintln!(
                            "draw\t{}\t{:08x}\twindow={}\tx={}\ty={}\t{text}\traw={raw}",
                            draw.location.page, draw.location.offset, draw.window, draw.x, draw.y
                        );
                    }
                }
                Event::Choice { location } => {
                    if trace {
                        eprintln!(
                            "choice\t{}\t{:08x}\toptions={}",
                            location.page,
                            location.offset,
                            vm.options().len()
                        );
                    }
                    for (index, option) in vm.options().iter().enumerate() {
                        if trace {
                            let raw: String = option
                                .bytes
                                .iter()
                                .map(|byte| format!("{byte:02x}"))
                                .collect();
                            eprintln!("option\t{}\ttarget={:08x}\t{raw}", index + 1, option.target);
                        }
                        let bytes = expand_message(&option.bytes);
                        let (text, _) = encoding.decode_without_bom_handling(&bytes);
                        writeln!(out, "[{}] {text}", index + 1)?;
                    }
                    out.flush()?;
                    let answer = if let Some(choices) = &mut choices {
                        let Some(answer) = choices.pop_front() else {
                            eprintln!("stopped: choices exhausted");
                            return Ok(3);
                        };
                        answer
                    } else {
                        loop {
                            let mut line = String::new();
                            eprint!("choice> ");
                            if io::stdin().lock().read_line(&mut line)? == 0 {
                                eprintln!("stopped: end of choice input");
                                return Ok(4);
                            }
                            let answer = line.trim();
                            if answer == "cancel" {
                                break 0;
                            }
                            if let Ok(number) = answer.parse::<usize>()
                                && (1..=vm.options().len()).contains(&number)
                            {
                                break number;
                            }
                            eprintln!(
                                "invalid choice input: enter 1..={} or cancel",
                                vm.options().len()
                            );
                        }
                    };
                    vm.choose(answer)?;
                }
            }
        }
    }
    Ok(0)
}

fn report(vm: &Vm, host: &TextHost) {
    let coverage = vm.coverage();
    eprintln!(
        "coverage: instructions={} distinct-commands={} messages={} draws={} choices={} seed={} clock-baseline={}",
        coverage.instructions,
        coverage.commands.len(),
        coverage.messages,
        coverage.draws,
        coverage.choices,
        host.seed,
        host.baseline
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
        let mut host = TextHost::new(1, 0);
        let values: Vec<_> = (0..5).map(|_| host.random(100)).collect();
        assert_eq!(values, [1, 14, 76, 46, 54]);
        assert_eq!(host.random(0), 1);
    }

    #[test]
    fn random_results_and_states_match_native_signed_seed_and_wrap_cases() {
        let cases = [
            (0, [101, 101, 101, 101, 101, 1, 0], [2147483647; 7]),
            (
                1,
                [1, 14, 76, 46, 54, 1, 3084],
                [
                    16807, 282475249, 1622650073, 984943658, 1144108930, 470211272, 101027544,
                ],
            ),
            (
                u32::MAX,
                [100, 87, 25, 55, 47, 1, 62452],
                [
                    2147466840, 1865008398, 524833574, 1162539989, 1003374717, 1677272375,
                    2046456103,
                ],
            ),
            (
                0x80000000,
                [100, 87, 25, 55, 47, 1, 62452],
                [
                    2147466840, 1865008398, 524833574, 1162539989, 1003374717, 1677272375,
                    2046456103,
                ],
            ),
            (
                123456789,
                [22, 96, 83, 57, 42, 1, 16881],
                [
                    469049721, 2053676357, 1781357515, 1206231778, 891865166, 141988902, 553144097,
                ],
            ),
            (2147483647, [101, 101, 101, 101, 101, 1, 0], [2147483647; 7]),
        ];
        for (seed, results, states) in cases {
            let mut host = TextHost::new(seed, 0);
            for (index, upper) in [100, 100, 100, 100, 100, 0, 65535].into_iter().enumerate() {
                assert_eq!(
                    host.random(upper),
                    results[index],
                    "seed={seed}, step={index}"
                );
                assert_eq!(host.random, states[index], "seed={seed}, step={index}");
            }
        }
    }
}
