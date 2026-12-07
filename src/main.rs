use std::process::ExitCode;

use phaseboard::cli::{self, Command};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match cli::parse(&args) {
        Ok(Command::Help) => {
            print!("{}", cli::help_text());
            ExitCode::SUCCESS
        }
        Ok(Command::Version) => {
            println!("phaseboard {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Ok(Command::Serve | Command::Mcp) => {
            eprintln!("Not implemented yet.");
            ExitCode::from(2)
        }
        Err(msg) => {
            eprintln!("{msg}\n\n{}", cli::help_text());
            ExitCode::from(2)
        }
    }
}
