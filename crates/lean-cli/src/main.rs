//! `alean`: lists a repository's marked shortcuts and runs the pinned ripwire engine.

use std::process::ExitCode;

use clap::{Parser, Subcommand};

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
}

fn version_line() -> String {
    format!("alean {VERSION}")
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Version => println!("{}", version_line()),
    }
    ExitCode::SUCCESS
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
    fn version_line_names_the_workspace_version() {
        assert_eq!(
            version_line(),
            format!("alean {}", env!("CARGO_PKG_VERSION"))
        );
    }

    #[test]
    fn version_subcommand_parses() {
        let cli = Cli::try_parse_from(["alean", "version"]).unwrap();
        assert!(matches!(cli.command, Command::Version));
    }
}
