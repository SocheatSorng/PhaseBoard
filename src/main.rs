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
        Ok(Command::Mcp) => run_mcp(),
        Ok(Command::Serve) => {
            eprintln!("Not implemented yet.");
            ExitCode::from(2)
        }
        Err(msg) => {
            eprintln!("{msg}\n\n{}", cli::help_text());
            ExitCode::from(2)
        }
    }
}

fn run_mcp() -> ExitCode {
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("phaseboard mcp: cannot start: {e}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(phaseboard::mcp::run()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("phaseboard mcp: {e}");
            ExitCode::FAILURE
        }
    }
}
