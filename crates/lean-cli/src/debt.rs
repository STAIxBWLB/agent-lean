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
    /// Count markers inside comments and list files using fallback line rules.
    #[arg(long)]
    comments: bool,
    /// Marker word to look for (written as `<word>:`).
    #[arg(long, value_name = "WORD", default_value = "ponytail", value_parser = parse_word)]
    marker: String,
    /// Add the commit and age in days of each marker from git blame.
    #[arg(long)]
    age: bool,
    /// Exit 1 for an empty marker, or 3 if only fallback markers are empty with --comments.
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
    for a in &ledger.age_unknown {
        out.push_str(&format!("no age {}:{}  ({})\n", a.path, a.line, a.reason));
    }
    for s in &ledger.skipped {
        out.push_str(&format!("skipped {}  ({})\n", s.path, s.reason));
    }
    if let Some(coverage) = &ledger.comments {
        for path in &coverage.unsupported_files {
            out.push_str(&format!("comment scan unsupported (line rules): {path}\n"));
        }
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
            comments: args.comments.then_some(lean_code::comments::ranges),
        },
    );
    if let Some(reason) = &ledger.reason {
        diag!("alean: {reason}");
        for note in &ledger.notes {
            diag!("alean: {note}");
        }
    }
    for a in ledger
        .age_unknown
        .iter()
        .filter(|a| a.reason.starts_with("blame-failed"))
    {
        diag!("alean: no age for {}:{}: {}", a.path, a.line, a.reason);
    }
    let out = if args.json {
        let mut s = serde_json::to_string_pretty(&ledger).expect("ledger serializes");
        s.push('\n');
        s
    } else {
        table(&ledger)
    };
    let mut stdout = std::io::stdout().lock();
    if let Err(e) = stdout
        .write_all(out.as_bytes())
        .and_then(|()| stdout.flush())
    {
        // The caller did not get the whole ledger: say so and do not report success.
        if e.kind() != std::io::ErrorKind::BrokenPipe {
            diag!("alean: writing the ledger failed: {e}");
        }
        return ExitCode::from(3);
    }
    match ledger.status {
        Status::Unknown => ExitCode::from(3),
        Status::Known if matches!(args.fail_on, Some(FailOn::Empty)) && ledger.totals.empty > 0 => {
            if let Some(coverage) = &ledger.comments
                && ledger
                    .markers
                    .iter()
                    .filter(|m| m.empty)
                    .all(|m| coverage.unsupported_files.contains(&m.path))
            {
                diag!("alean: empty markers under fallback rules, inspect the listed files");
                return ExitCode::from(3);
            }
            ExitCode::from(1)
        }
        Status::Known => ExitCode::SUCCESS,
    }
}
