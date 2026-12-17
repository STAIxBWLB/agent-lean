//! `alean`: code facts, a repository's marked shortcuts, and an optional pinned ripwire engine.

use std::io::Write;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// Write a diagnostic line to stderr, ignoring a failed write: a full or closed stderr must not
/// change the answer on stdout or the exit code, as `eprintln!` would by panicking (#72).
macro_rules! diag {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($arg)*);
    }};
}

mod clones;
mod debt;
mod delta;
mod engine;
mod facts;
mod hook;
mod rw;

/// The version printed by `alean version`.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The file in the release archive that holds the text of `alean block`, as
/// `alean manifest --json` names it.
const BLOCK_FILE: &str = "alean-block.md";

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
    /// Print the tool manifest that agent-suite reads.
    Manifest(ManifestArgs),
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

#[derive(clap::Args)]
struct ManifestArgs {
    /// Print JSON (the only format).
    #[arg(long, required = true)]
    json: bool,
}

/// The manifest: fields of agent-suite `contracts/tool-manifest-v1.schema.json`.
fn manifest() -> serde_json::Value {
    serde_json::json!({
        "version": VERSION,
        "name": "alean",
        "instructionBlock": BLOCK_FILE,
    })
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
        Command::Manifest(args) => {
            // `--json` is required: JSON is the only format.
            debug_assert!(args.json);
            // A failed write (a full device) is exit 3, as for the other JSON reports.
            let mut out = std::io::stdout().lock();
            match writeln!(out, "{}", manifest()).and_then(|()| out.flush()) {
                Ok(()) => ExitCode::SUCCESS,
                Err(_) => ExitCode::from(3),
            }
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

    #[test]
    fn manifest_names_the_version_and_the_block_file() {
        assert!(Cli::try_parse_from(["alean", "manifest"]).is_err());
        assert!(Cli::try_parse_from(["alean", "manifest", "--json"]).is_ok());
        let m = manifest();
        assert_eq!(m["version"], VERSION);
        assert_eq!(m["name"], "alean");
        assert_eq!(m["instructionBlock"], BLOCK_FILE);
        assert_eq!(m.as_object().unwrap().len(), 3);
    }
}
