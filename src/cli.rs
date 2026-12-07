//! Command-line parsing. Kept dependency-free; the docs-drift test checks the README against
//! [`COMMANDS`].

use std::fmt::Write as _;

/// Every subcommand, with the one-line help shown by `phaseboard help`.
pub const COMMANDS: &[(&str, &str)] = &[
    ("serve", "Start the web UI on http://127.0.0.1 (local only)"),
    ("mcp", "Run the MCP server over stdio, for Claude"),
    ("version", "Print the version"),
    ("help", "Print this help"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Serve,
    Mcp,
    Version,
    Help,
}

/// Parses the arguments after the program name.
///
/// # Errors
/// Returns a message naming the unknown command or the extra argument.
pub fn parse(args: &[String]) -> Result<Command, String> {
    let cmd = match args.first().map(String::as_str) {
        None | Some("help" | "--help" | "-h") => Command::Help,
        Some("serve") => Command::Serve,
        Some("mcp") => Command::Mcp,
        Some("version" | "--version" | "-V") => Command::Version,
        Some(other) => return Err(format!("unknown command: {other}")),
    };
    if let Some(extra) = args.get(1) {
        return Err(format!("unexpected argument: {extra}"));
    }
    Ok(cmd)
}

#[must_use]
pub fn help_text() -> String {
    let mut out = format!(
        "PhaseBoard {}\n\nUsage: phaseboard <command>\n\nCommands:\n",
        env!("CARGO_PKG_VERSION")
    );
    for (name, about) in COMMANDS {
        let _ = writeln!(out, "  {name:<10}{about}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn parses_each_command() {
        assert_eq!(parse(&args(&["serve"])), Ok(Command::Serve));
        assert_eq!(parse(&args(&["mcp"])), Ok(Command::Mcp));
        assert_eq!(parse(&args(&["version"])), Ok(Command::Version));
        assert_eq!(parse(&args(&[])), Ok(Command::Help));
    }

    #[test]
    fn rejects_unknown_and_extra_arguments() {
        assert!(parse(&args(&["serv"])).is_err());
        assert!(parse(&args(&["serve", "--host"])).is_err());
    }

    #[test]
    fn help_lists_every_command() {
        let help = help_text();
        for (name, _) in COMMANDS {
            assert!(help.contains(name), "help is missing {name}");
        }
    }
}
