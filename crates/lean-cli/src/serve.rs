//! `alean serve`, `alean serve status [--json]`, `alean serve stop`.

use std::process::ExitCode;

use clap::{Args, Subcommand};
use lean_engine::{Context, PIN, current_platform, data_dir};
use lean_serve::{
    Config, Ended, Paths, Reply,
    client::{self, NoReply},
    server,
};

#[derive(Args)]
pub struct ServeArgs {
    #[command(subcommand)]
    command: Option<ServeCommand>,
}

#[derive(Subcommand)]
enum ServeCommand {
    /// List the engines of the running server: root, state, resident memory, idle time.
    Status {
        /// Print `lean.serve/v1` JSON.
        #[arg(long)]
        json: bool,
    },
    /// Ask the running server to exit.
    Stop,
}

/// The server paths for this `alean` version and the pinned engine, or `None` when this
/// machine has no pin, no data directory, or a socket path too long.
pub fn paths() -> Option<Paths> {
    let pin = PIN.for_platform(&current_platform())?;
    Paths::new(&data_dir()?, crate::VERSION, pin.binary_sha256)
}

pub fn run(args: ServeArgs) -> ExitCode {
    let Some(paths) = paths() else {
        eprintln!(
            "alean serve: no server here (no engine pin for this platform, no data directory, or a socket path too long)"
        );
        return ExitCode::from(3);
    };
    match args.command {
        None => serve(paths),
        Some(ServeCommand::Status { json }) => status(&paths, json),
        Some(ServeCommand::Stop) => stop(&paths),
    }
}

fn serve(paths: Paths) -> ExitCode {
    match server::run(Config::new(paths, PIN, Context::from_env())) {
        Ok(Ended::Served) => ExitCode::SUCCESS,
        Ok(Ended::AlreadyRunning) => {
            eprintln!("alean serve: a server is already running");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("alean serve: {e}");
            ExitCode::from(1)
        }
    }
}

fn status(paths: &Paths, json: bool) -> ExitCode {
    let (running, pid, engines) = match client::status(paths) {
        Ok(Reply::Status { pid, engines, .. }) => (true, Some(pid), engines),
        Err(NoReply::NoServer) => (false, None, Vec::new()),
        Ok(_) => return fail("unexpected reply"),
        Err(NoReply::Refused(e) | NoReply::Failed(e)) => return fail(&e),
    };
    if json {
        let v = serde_json::json!({
            "v": 1, "kind": "lean.serve", "running": running, "pid": pid, "engines": engines,
        });
        println!("{v}");
    } else if !running {
        println!("no server running");
    } else {
        println!("server pid {}", pid.unwrap_or(0));
        if engines.is_empty() {
            println!("no engines");
        }
        for e in engines {
            let rss = e
                .rss_bytes
                .map_or("-".to_string(), |b| format!("{} MB", b / (1024 * 1024)));
            println!("{}\t{}\t{}\tidle {}s", e.state, rss, e.root, e.idle_s);
        }
    }
    ExitCode::SUCCESS
}

fn stop(paths: &Paths) -> ExitCode {
    match client::stop(paths) {
        Ok(Reply::Stopping { .. }) => {
            println!("server stopping");
            ExitCode::SUCCESS
        }
        Err(NoReply::NoServer) => {
            println!("no server running");
            ExitCode::SUCCESS
        }
        Ok(_) => fail("unexpected reply"),
        Err(NoReply::Refused(e) | NoReply::Failed(e)) => fail(&e),
    }
}

fn fail(e: &str) -> ExitCode {
    eprintln!("alean serve: {e}");
    ExitCode::from(1)
}
