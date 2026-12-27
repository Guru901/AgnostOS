use crate::globals::command::COMMAND_NAMES;
use alloc::{borrow::Cow, string::String, vec::Vec};

/// Built-in command names. `Empty` is a blank line; `Unknown` is not in the table.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum Command {
    Help,
    About,
    History,
    Echo,
    Meminfo,
    Taskinfo,
    Font,
    Clear,
    Shutdown,
    Empty,
    Unknown,
    Uptime,
    Ping,
    Ls,
    Cat,
    Stat,
}

/// Returns a command name only when `prefix` identifies exactly one command.
///
/// Completing ambiguous prefixes would make Tab choose an arbitrary command,
/// so those prefixes intentionally remain unchanged.
pub(crate) fn complete_command(prefix: &str) -> Option<&'static str> {
    if prefix.is_empty() || prefix.chars().any(char::is_whitespace) {
        return None;
    }

    let mut matches = COMMAND_NAMES
        .iter()
        .copied()
        .filter(|command| command.starts_with(prefix));
    let command = matches.next()?;

    matches.next().is_none().then_some(command)
}

/// One parsed line: verb, positional args, and dash-prefixed flags.
pub(crate) struct ParsedCommand<'a> {
    pub(crate) command: Command,
    pub(crate) args: Vec<Cow<'a, str>>,
    pub(crate) flags: Vec<Cow<'a, str>>,
    pub(crate) syntax_error: bool,
}

/// Classifies the command and parses its arguments. Filesystem paths support quotes and escapes.
pub(crate) fn parse(input: &str) -> ParsedCommand<'_> {
    let mut tokens = input.split_whitespace();
    let name = tokens.next().unwrap_or("");
    let command = match name {
        "help" => Command::Help,
        "about" => Command::About,
        "history" => Command::History,
        "echo" => Command::Echo,
        "meminfo" => Command::Meminfo,
        "taskinfo" => Command::Taskinfo,
        "font" => Command::Font,
        "clear" => Command::Clear,
        "shutdown" => Command::Shutdown,
        "uptime" => Command::Uptime,
        "ping" => Command::Ping,
        "ls" => Command::Ls,
        "cat" => Command::Cat,
        "stat" => Command::Stat,
        "" => Command::Empty,
        _ => Command::Unknown,
    };
    let mut args = Vec::new();
    let mut flags = Vec::new();
    let mut syntax_error = false;
    if matches!(command, Command::Ls | Command::Cat | Command::Stat) {
        let remainder = &input.trim_start()[name.len()..];
        match path_tokens(remainder) {
            Some(tokens) => {
                for token in tokens {
                    if token.starts_with('-') {
                        flags.push(Cow::Owned(token));
                    } else {
                        args.push(Cow::Owned(token));
                    }
                }
            }
            None => syntax_error = true,
        }
    } else {
        for token in tokens {
            if token.starts_with('-') {
                flags.push(Cow::Borrowed(token));
            } else {
                args.push(Cow::Borrowed(token));
            }
        }
    }
    ParsedCommand {
        command,
        args,
        flags,
        syntax_error,
    }
}

/// Split filesystem arguments, retaining whitespace inside quotes or after a backslash.
/// An unfinished quote or escape is a syntax error.
fn path_tokens(input: &str) -> Option<Vec<String>> {
    let mut tokens = Vec::new();
    let mut token = String::new();
    let mut quote = None;
    let mut escaped = false;
    let mut started = false;
    for ch in input.chars() {
        if escaped {
            token.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
            started = true;
        } else if let Some(delimiter) = quote {
            if ch == delimiter {
                quote = None;
            } else {
                token.push(ch);
            }
        } else if ch == '\'' || ch == '"' {
            quote = Some(ch);
            started = true;
        } else if ch.is_whitespace() {
            if started {
                tokens.push(core::mem::take(&mut token));
                started = false;
            }
        } else {
            token.push(ch);
            started = true;
        }
    }
    if escaped || quote.is_some() {
        return None;
    }
    if started {
        tokens.push(token);
    }
    Some(tokens)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parser_separates_command_arguments_and_flags() {
        let parsed = parse("font --temporary 24");
        assert_eq!(parsed.command, Command::Font);
        assert_eq!(parsed.flags.as_slice(), ["--temporary"]);
        assert_eq!(parsed.args.as_slice(), ["24"]);
    }

    #[test]
    fn parser_recognizes_filesystem_commands() {
        let parsed = parse("cat /docs/about.txt");
        assert_eq!(parsed.command, Command::Cat);
        assert_eq!(parsed.args.as_slice(), ["/docs/about.txt"]);
        assert_eq!(parse("ls").command, Command::Ls);
        assert_eq!(complete_command("ca"), Some("cat"));
        assert_eq!(complete_command("ls"), Some("ls"));
    }

    #[test]
    fn filesystem_paths_support_quotes_and_escapes() {
        for input in [
            r#"cat "/docs/hello world.txt""#,
            r"cat /docs/hello\ world.txt",
            "cat '/docs/hello world.txt'",
        ] {
            let parsed = parse(input);
            assert!(!parsed.syntax_error);
            assert_eq!(parsed.args.as_slice(), ["/docs/hello world.txt"]);
            assert!(parsed.flags.is_empty());
        }
        let parsed = parse(r#"ls --all "/docs/my folder""#);
        assert_eq!(parsed.flags.as_slice(), ["--all"]);
        assert_eq!(parsed.args.as_slice(), ["/docs/my folder"]);
        assert!(parse("cat \"unfinished").syntax_error);
        assert!(parse("ls trailing\\").syntax_error);
    }

    #[test]
    fn parser_recognizes_uptime() {
        let parsed = parse("uptime");
        assert_eq!(parsed.command, Command::Uptime);
        assert!(parsed.args.is_empty());
        assert!(parsed.flags.is_empty());
    }

    #[test]
    fn parser_preserves_ping_flags_for_dispatch_validation() {
        let parsed = parse("ping --count 2 example.com");
        assert_eq!(parsed.command, Command::Ping);
        assert_eq!(parsed.flags.as_slice(), ["--count"]);
        assert_eq!(parsed.args.as_slice(), ["2", "example.com"]);
    }

    #[test]
    fn parser_recognizes_taskinfo() {
        let parsed = parse("taskinfo");
        assert_eq!(parsed.command, Command::Taskinfo);
        assert!(parsed.args.is_empty());
        assert!(parsed.flags.is_empty());
    }

    #[test]
    fn autocomplete_returns_the_single_matching_command() {
        assert_eq!(complete_command("upt"), Some("uptime"));
        assert_eq!(complete_command("task"), Some("taskinfo"));
    }

    #[test]
    fn autocomplete_leaves_ambiguous_or_non_command_input_alone() {
        assert_eq!(complete_command("h"), None);
        assert_eq!(complete_command("nope"), None);
        assert_eq!(complete_command("echo hello"), None);
    }
}
