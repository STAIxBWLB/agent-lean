//! `alean delta A..B`: facts about a committed range.

use std::io::Write;
use std::process::ExitCode;

use clap::Args;
use lean_core::delta::{Change, Delta, Range, Status, parse_range};

#[derive(Args)]
pub struct DeltaArgs {
    /// The range A..B; an empty side is HEAD. A...B is refused.
    #[arg(value_name = "A..B", value_parser = parse_range, allow_hyphen_values = true)]
    range: Range,
    /// Print the lean.delta/v1 JSON contract instead of a table.
    #[arg(long)]
    json: bool,
}

fn letter(c: Change) -> char {
    match c {
        Change::Added => 'A',
        Change::Modified => 'M',
        Change::Deleted => 'D',
        Change::Renamed => 'R',
        Change::Type => 'T',
    }
}

fn count(n: Option<u64>) -> String {
    n.map_or_else(|| "-".to_string(), |n| n.to_string())
}

fn table(d: &Delta) -> String {
    let mut out = String::new();
    if let Some(reason) = &d.reason {
        out.push_str(&format!("unknown: {reason}\n"));
        return out;
    }
    let short = |h: &str| h.chars().take(12).collect::<String>();
    out.push_str(&format!("{}..{}\n", short(&d.base), short(&d.head)));
    for f in &d.files {
        let path = match &f.old_path {
            Some(old) => format!("{old} -> {}", f.path),
            None => f.path.clone(),
        };
        out.push_str(&format!(
            "{} {}  +{} -{}\n",
            letter(f.change),
            path,
            count(f.added),
            count(f.removed)
        ));
    }
    for dep in &d.dependencies.added {
        out.push_str(&format!(
            "dependency added {} in {}\n",
            dep.name, dep.manifest
        ));
    }
    for dep in &d.dependencies.removed {
        out.push_str(&format!(
            "dependency removed {} in {}\n",
            dep.name, dep.manifest
        ));
    }
    for u in &d.dependencies.unread {
        out.push_str(&format!("manifest not read {} ({})\n", u.path, u.reason));
    }
    for m in &d.markers.added {
        out.push_str(&format!("marker added {}:{}  {}\n", m.path, m.line, m.text));
    }
    for m in &d.markers.removed {
        out.push_str(&format!(
            "marker removed {}:{}  {}\n",
            m.path, m.line, m.text
        ));
    }
    for u in &d.markers.unread {
        out.push_str(&format!("markers not read {} ({})\n", u.path, u.reason));
    }
    let t = &d.totals;
    out.push_str(&format!(
        "{} files ({} new), +{} -{}, {} dependencies added, {} removed, {} markers added, {} removed\n",
        t.files,
        t.new_files,
        t.added,
        t.removed,
        d.dependencies.added.len(),
        d.dependencies.removed.len(),
        d.markers.added.len(),
        d.markers.removed.len()
    ));
    out
}

pub fn run(args: DeltaArgs) -> ExitCode {
    let cwd = std::env::current_dir().unwrap_or_else(|_| ".".into());
    let d = lean_core::delta::delta(&cwd, &args.range);
    if let Some(reason) = &d.reason {
        eprintln!("alean: {reason}");
        for note in &d.notes {
            eprintln!("alean: {note}");
        }
    }
    let out = if args.json {
        let mut s = serde_json::to_string_pretty(&d).expect("delta serializes");
        s.push('\n');
        s
    } else {
        table(&d)
    };
    let mut stdout = std::io::stdout().lock();
    if let Err(e) = stdout
        .write_all(out.as_bytes())
        .and_then(|()| stdout.flush())
    {
        if e.kind() != std::io::ErrorKind::BrokenPipe {
            eprintln!("alean: writing the delta failed: {e}");
        }
        return ExitCode::from(3);
    }
    match d.status {
        Status::Known => ExitCode::SUCCESS,
        Status::Unknown => ExitCode::from(3),
    }
}
