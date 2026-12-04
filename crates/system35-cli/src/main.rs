//! `system35`: command-line tools for AliceSoft System 3.5 game files.

use std::process::ExitCode;

const USAGE: &str = "usage: system35 <command> [args]\n\ncommands are added milestone by milestone; none are available yet.";

fn main() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}
