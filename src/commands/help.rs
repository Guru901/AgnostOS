use super::parser::{Command, parse};

/// Prints help text for a specific command, or a full command listing if
/// no argument is given.
///
/// Usage: `help [command]`
pub(crate) fn help(args: &[&str]) {
    if let Some(cmd) = args.first() {
        let command = parse(cmd).command;
        match command {
            Command::Ls => {
                kprintln!("ls - list a boot filesystem directory");
                kprintln!("usage: ls [path]");
            }
            Command::Stat => {
                kprintln!("stat - show filesystem metadata");
                kprintln!("usage: stat <path>");
            }
            Command::Cat => {
                kprintln!("cat - print a boot filesystem file");
                kprintln!("usage: cat <path>");
            }
            Command::Help => {
                kprintln!("help - show available commands");
                kprintln!("usage: help [command]");
                kprintln!("example: help echo");
            }
            Command::Echo => {
                kprintln!("echo - print text to the screen");
                kprintln!("usage: echo <text>");
                kprintln!("example: echo hello world");
            }
            Command::Clear => {
                kprintln!("clear - clear the screen and reset cursor");
                kprintln!("usage: clear");
            }
            Command::About => {
                kprintln!("about - show information about AgnostOS");
                kprintln!("usage: about");
            }
            Command::History => {
                kprintln!("history - reprint visible screen history");
                kprintln!("usage: history");
            }
            Command::Font => {
                kprintln!("font - change the font size");
                kprintln!("usage: font <16|20|24|32>");
                kprintln!("example: font 24");
            }
            Command::Meminfo => {
                kprintln!("meminfo - show heap memory information");
                kprintln!("usage: meminfo");
            }
            Command::Taskinfo => {
                kprintln!("taskinfo - show scheduler task statistics");
                kprintln!("usage: taskinfo");
            }
            Command::Uptime => {
                kprintln!("uptime - tells how long the system has been running for");
                kprintln!("usage: uptime");
            }
            Command::Ping => {
                kprintln!("ping - send an ICMP echo request to an IPv4 address or hostname");
                kprintln!("usage: ping <address>");
                kprintln!("network interfaces and DNS are not available yet");
            }
            Command::Shutdown => {
                kprintln!("shutdown - shuts the machine down instantly");
                kprintln!("usage: shutdown");
            }
            Command::Unknown => kprintln!("unknown command: {}", cmd),
            Command::Empty => {}
        }
    } else {
        kprintln!("AgnostOS shell - available commands:");
        kprintln!("");
        kprintln!("  help      show this message, or help for a specific command");
        kprintln!("  ls        list a boot filesystem directory");
        kprintln!("  cat       print a boot filesystem file");
        kprintln!("  stat      show filesystem metadata");
        kprintln!("  echo      print text to the screen");
        kprintln!("  clear     clear the screen");
        kprintln!("  about     show OS information");
        kprintln!("  history   reprint screen history");
        kprintln!("  font      change font size");
        kprintln!("  meminfo   show heap memory information");
        kprintln!("  taskinfo  show scheduler task statistics");
        kprintln!("  uptime    tells how long the system has been running for");
        kprintln!("  ping      send an ICMP echo request");
        kprintln!("  shutdown  shuts the machine down");
        kprintln!("");
        kprintln!("tip: type 'help <command>' for more details");
        kprintln!("tip: ctrl+c to cancel, ctrl+plus/minus to zoom");
    }
}
