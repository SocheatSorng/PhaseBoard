use std::process::ExitCode;

use phaseboard::cli::{self, Command};
use phaseboard::repo::{Actor, Repo};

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
        Ok(Command::Serve) => run_serve(),
        Err(msg) => {
            eprintln!("{msg}\n\n{}", cli::help_text());
            ExitCode::from(2)
        }
    }
}

fn runtime(cmd: &str) -> Option<tokio::runtime::Runtime> {
    match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => Some(rt),
        Err(e) => {
            eprintln!("phaseboard {cmd}: cannot start: {e}");
            None
        }
    }
}

fn run_serve() -> ExitCode {
    let Some(runtime) = runtime("serve") else {
        return ExitCode::FAILURE;
    };
    let run = async {
        let path = phaseboard::db::resolve_path()?;
        let pool = phaseboard::db::open(&path).await?;
        eprintln!("phaseboard serve: using {}", path.display());
        let repo = Repo::new(pool.clone(), Actor::Web);
        let served = phaseboard::web::serve(repo, phaseboard::net::DEFAULT_PORT).await;
        pool.close().await;
        served?;
        Ok::<(), Box<dyn std::error::Error>>(())
    };
    match runtime.block_on(run) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("phaseboard serve: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run_mcp() -> ExitCode {
    let Some(runtime) = runtime("mcp") else {
        return ExitCode::FAILURE;
    };
    match runtime.block_on(phaseboard::mcp::run()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("phaseboard mcp: {e}");
            ExitCode::FAILURE
        }
    }
}
