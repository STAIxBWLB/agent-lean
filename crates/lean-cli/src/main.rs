//! `alean`: lists a repository's marked shortcuts and runs the pinned ripwire engine.

use std::process::ExitCode;

use clap::{Parser, Subcommand};

mod debt;
mod delta;
mod engine;
mod facts;
mod rw;
mod serve;

/// The version printed by `alean version`.
const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Parser)]
#[command(name = "alean", version = VERSION, about = "Repository shortcuts and the pinned ripwire engine")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Print the alean version.
    Version,
    /// List the marked shortcuts of the current git work tree.
    Debt(debt::DebtArgs),
    /// Facts about a committed range A..B: files, dependencies, markers.
    Delta(delta::DeltaArgs),
    /// The pinned ripwire engine.
    Engine(engine::EngineArgs),
    /// Checked facts from one engine run: at, callers, callees, pr-context.
    Facts(facts::FactsArgs),
    /// Run the verified ripwire engine with the arguments unchanged.
    Rw(rw::RwArgs),
    /// The warm engine server: run it, list its engines, or stop it.
    Serve(serve::ServeArgs),
}

fn version_line() -> String {
    format!("alean {VERSION}")
}

fn main() -> ExitCode {
    // `rw` takes its arguments verbatim, `--` included: clap would drop a leading `--`.
    let mut raw = std::env::args_os().skip(1);
    if raw.next().is_some_and(|c| c == "rw") {
        return rw::run(raw.collect());
    }
    match Cli::parse().command {
        Command::Version => {
            println!("{}", version_line());
            ExitCode::SUCCESS
        }
        Command::Debt(args) => debt::run(args),
        Command::Delta(args) => delta::run(args),
        Command::Engine(args) => engine::run(args),
        Command::Facts(args) => facts::run(args),
        Command::Rw(args) => rw::run(args.args),
        Command::Serve(args) => serve::run(args),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn version_subcommand_parses() {
        let cli = Cli::try_parse_from(["alean", "version"]).unwrap();
        assert!(matches!(cli.command, Command::Version));
    }
}
