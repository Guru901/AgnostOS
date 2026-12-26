//! Shell command parse-and-dispatch.
//!
//! Filesystem paths support quoting and escaping. Other arguments use whitespace.
//! After the command token, tokens starting
//! with `-` are flags; the rest are positional arguments. Unrecognized names become
//! [`parser::Command::Unknown`].

mod files;
#[cfg_attr(
    feature = "profiling",
    agnostos_profile_macro::profiled_module("src/commands/help.rs")
)]
mod help;
#[cfg_attr(
    feature = "profiling",
    agnostos_profile_macro::profiled_module("src/commands/parser.rs")
)]
mod parser;
#[cfg_attr(
    feature = "profiling",
    agnostos_profile_macro::profiled_module("src/commands/ping.rs")
)]
mod ping;
#[cfg_attr(
    feature = "profiling",
    agnostos_profile_macro::profiled_module("src/commands/shutdown.rs")
)]
mod shutdown;

use crate::{commands::help::help, console, memory, task, timer};
use noto_sans_mono_bitmap::RasterHeight;
use parser::{Command, parse};

/// Parses and dispatches a command string.
///
/// Splits the input into a command name, flags (tokens starting with `-`),
/// and positional arguments. Dispatches to the appropriate handler or prints
/// "Unknown command" if the command is not recognized.
pub(crate) fn run_command(command: &str) {
    let parsed = parse(command);
    if parsed.syntax_error {
        kprintln!("Invalid path syntax: unfinished quote or escape");
        return;
    }
    let flags = parsed.flags;
    let args: alloc::vec::Vec<&str> = parsed.args.iter().map(|arg| arg.as_ref()).collect();

    match parsed.command {
        Command::Help => help(&args),
        Command::About => {
            kprintln!("AgnostOS v0.1 - written in Rust \n codeberg.com/guru901/agnostos");
        }
        Command::History => console::print_history(),
        Command::Echo => kprintln!("{}", args.join(" ")),
        Command::Meminfo => memory::MemorySummary::meminfo(),
        Command::Taskinfo => task::SchedulerStats::taskinfo(),
        Command::Font => match args.first().copied().unwrap_or("") {
            "16" => console::set_font_size(RasterHeight::Size16),
            "20" => console::set_font_size(RasterHeight::Size20),
            "24" => console::set_font_size(RasterHeight::Size24),
            "32" => console::set_font_size(RasterHeight::Size32),
            _ => kprintln!("usage: font <16|20|24|32>"),
        },
        Command::Clear => console::reset(),
        Command::Shutdown => shutdown::exit_qemu(shutdown::QemuExitCode::SUCCESS),
        Command::Uptime => kprintln!("{}", timer::uptime()),
        Command::Ping if flags.is_empty() => ping::ping(&args),
        Command::Ping => kprintln!("usage: ping <IPv4 address or hostname>"),
        Command::Ls if flags.is_empty() => files::ls(&args),
        Command::Cat if flags.is_empty() => files::cat(&args),
        Command::Ls => kprintln!("usage: ls [path]"),
        Command::Cat => kprintln!("usage: cat <path>"),
        Command::Stat if flags.is_empty() => files::stat(&args),
        Command::Stat => kprintln!("usage: stat <path>"),
        Command::Empty => {}
        Command::Unknown => kprintln!("Unknown command"),
    }
}

/// Forwards Tab completion to the parser (unique prefix only).
pub(crate) fn complete_command(prefix: &str) -> Option<&'static str> {
    parser::complete_command(prefix)
}
