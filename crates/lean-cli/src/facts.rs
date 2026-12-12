//! `alean facts`: checked facts from one engine run, always as `lean.facts/v1` JSON.

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Subcommand};
use lean_engine::capture::FACTS_LIMITS;
use lean_engine::facts::{Query, Status, check_value, parse_at};
use lean_engine::{Context, PIN};

#[derive(Args)]
pub struct FactsArgs {
    /// The repository; the current directory by default.
    #[arg(long, global = true, value_name = "DIR")]
    root: Option<PathBuf>,
    #[command(subcommand)]
    verb: Verb,
}

#[derive(Subcommand)]
enum Verb {
    /// The definitions enclosing one line, outermost first.
    At {
        #[arg(value_name = "FILE:LINE", value_parser = parse_at, allow_hyphen_values = true)]
        at: Query,
    },
    /// The direct callers of a symbol.
    Callers {
        #[arg(value_name = "SYMBOL", value_parser = check_value, allow_hyphen_values = true)]
        symbol: String,
    },
    /// What a symbol calls directly.
    Callees {
        #[arg(value_name = "SYMBOL", value_parser = check_value, allow_hyphen_values = true)]
        symbol: String,
    },
    /// The symbols changed since the merge base with BASE.
    PrContext {
        #[arg(value_name = "BASE", value_parser = check_value, allow_hyphen_values = true)]
        base: String,
    },
}

pub fn run(args: FactsArgs) -> ExitCode {
    let query = match args.verb {
        Verb::At { at } => at,
        Verb::Callers { symbol } => Query::Callers(symbol),
        Verb::Callees { symbol } => Query::Callees(symbol),
        Verb::PrContext { base } => Query::PrContext(base),
    };
    let ctx = Context::from_env();
    let dir = args.root.unwrap_or_else(|| ctx.cwd.clone());
    let f = lean_engine::facts::facts(&dir, &query, &PIN, &ctx, FACTS_LIMITS);
    let mut out = serde_json::to_string_pretty(&f).expect("facts serialize");
    out.push('\n');
    if std::io::stdout().write_all(out.as_bytes()).is_err() {
        return ExitCode::from(3);
    }
    match f.status {
        Status::Known => ExitCode::SUCCESS,
        Status::Unknown => ExitCode::from(3),
    }
}
