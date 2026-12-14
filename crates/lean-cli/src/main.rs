//! `alean`: code facts, a repository's marked shortcuts, and an optional pinned ripwire engine.

use std::process::ExitCode;

use clap::{Parser, Subcommand};

mod clones;
mod debt;
mod delta;
mod engine;
mod facts;
mod hook;
mod rw;

/// The version printed by `alean version`.
const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Parser)]
#[command(name = "alean", version = VERSION, about = "Code facts, repository shortcuts and an optional pinned ripwire engine")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Print the alean version.
    Version,
    /// Find duplicate and similar functions in a directory (also: alean DIR --clones).
    Clones(clones::ClonesArgs),
    /// List the marked shortcuts of the current git work tree.
    Debt(debt::DebtArgs),
    /// Facts about a committed range A..B: files, dependencies, markers.
    Delta(delta::DeltaArgs),
    /// The optional ripwire engine that `rw` and `delta --quality` use.
    Engine(engine::EngineArgs),
    /// Print the agent rules block.
    Block,
    /// Print Claude hook context without resolving the engine.
    Hook(hook::Args),
    /// Code facts read from the files git tracks: at, callers, callees, pr-context.
    Facts(facts::FactsArgs),
    /// Run the verified ripwire engine with the arguments unchanged.
    Rw(rw::RwArgs),
}

fn version_line() -> String {
    format!("alean {VERSION}")
}

fn main() -> ExitCode {
    let mut argv: Vec<_> = std::env::args_os().collect();
    // `rw` takes its arguments verbatim, `--` included: clap would drop a leading `--`.
    if argv.get(1).is_some_and(|c| c == "rw") {
        return rw::run(argv.into_iter().skip(2).collect());
    }
    let hook = argv.get(1).is_some_and(|c| c == "hook");
    let directory_first = !hook
        && argv.get(2).is_some_and(|arg| arg == "--clones")
        && !argv[1].as_encoded_bytes().starts_with(b"-");
    if directory_first {
        argv[2] = "clones".into();
        argv.swap(1, 2);
    }
    let command = if hook {
        let Some(event) = hook::parse_event(&argv[2..]) else {
            return ExitCode::SUCCESS;
        };
        Command::Hook(hook::Args { event })
    } else {
        Cli::parse_from(argv).command
    };
    match command {
        Command::Version => {
            println!("{}", version_line());
            ExitCode::SUCCESS
        }
        Command::Block => {
            print!("{}", lean_core::rules::rules_text());
            ExitCode::SUCCESS
        }
        Command::Hook(args) => hook::run(args.event),
        Command::Clones(args) => clones::run(args, directory_first),
        Command::Debt(args) => debt::run(args),
        Command::Delta(args) => delta::run(args),
        Command::Engine(args) => engine::run(args),
        Command::Facts(args) => facts::run(args),
        Command::Rw(args) => rw::run(args.args),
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
