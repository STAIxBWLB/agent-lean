//! `alean debt`: the marked shortcuts of the current work tree.

use std::io::Write;
use std::process::ExitCode;

use clap::{Args, ValueEnum};
use lean_core::{Ledger, Options, Status};

#[derive(Args)]
pub struct DebtArgs {
    /// Print the lean.debt/v1 JSON contract instead of a table.
    #[arg(long)]
    json: bool,
    /// Marker word to look for (written as `<word>:`).
    #[arg(long, value_name = "WORD", default_value = "ponytail", value_parser = parse_word)]
    marker: String,
    /// Add the commit and age in days of each marker from git blame.
    #[arg(long)]
    age: bool,
    /// Exit 1 when the ledger contains this kind of marker.
    #[arg(long, value_name = "KIND")]
    fail_on: Option<FailOn>,
}

#[derive(Clone, Copy, ValueEnum)]
enum FailOn {
    /// A marker with no text.
    Empty,
}

fn parse_word(s: &str) -> Result<String, String> {
    if s.is_empty() || s.chars().any(|c| c == ':' || c.is_whitespace()) {
        return Err("a marker word is non-empty with no ':' and no whitespace".into());
    }
    Ok(s.to_string())
}

fn table(ledger: &Ledger) -> String {
    let mut out = String::new();
    if let Some(reason) = &ledger.reason {
        out.push_str(&format!("unknown: {reason}\n"));
        return out;
    }
    for m in &ledger.markers {
        let text = if m.empty { "(empty)" } else { m.text.as_str() };
        let age = m
            .age
            .as_ref()
            .map(|a| format!("  [{}d {}]", a.days, &a.commit[..a.commit.len().min(9)]))
            .unwrap_or_default();
        out.push_str(&format!("{}:{}  {}{}\n", m.path, m.line, text, age));
    }
    for s in &ledger.skipped {
        out.push_str(&format!("skipped {}  ({})\n", s.path, s.reason));
    }
    let t = &ledger.totals;
    out.push_str(&format!(
        "{} markers ({} empty), {} mentions, {} files, {} skipped\n",
        t.markers,
        t.empty,
        t.mentions,
        t.files,
        ledger.skipped.len()
    ));
    out
}

pub fn run(args: DebtArgs) -> ExitCode {
    let cwd = std::env::current_dir().unwrap_or_else(|_| ".".into());
    let ledger = lean_core::debt(
        &cwd,
        &Options {
            marker: args.marker,
            age: args.age,
        },
    );
    let out = if args.json {
        let mut s = serde_json::to_string_pretty(&ledger).expect("ledger serializes");
        s.push('\n');
        s
    } else {
        table(&ledger)
    };
    let _ = std::io::stdout().lock().write_all(out.as_bytes());
    match ledger.status {
        Status::Unknown => ExitCode::from(3),
        Status::Known if matches!(args.fail_on, Some(FailOn::Empty)) && ledger.totals.empty > 0 => {
            ExitCode::from(1)
        }
        Status::Known => ExitCode::SUCCESS,
    }
}
