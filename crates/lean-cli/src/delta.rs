//! `alean delta A..B`: facts about a committed range.

use std::io::Write;
use std::process::ExitCode;

use clap::Args;
use lean_core::delta::{Change, Delta, Status, parse_range};
use lean_engine::capture::QUALITY_LIMITS;
use lean_engine::quality::{Options, Quality, cache_dir, quality};
use lean_engine::{Context, PIN};
use serde::Serialize;

#[derive(Args)]
pub struct DeltaArgs {
    /// The range A..B; an empty side is HEAD. A...B is refused.
    #[arg(value_name = "A..B|A", allow_hyphen_values = true)]
    range: String,
    /// Compare one commit A with files on disk, including nonignored untracked files.
    #[arg(long, conflicts_with = "quality")]
    worktree: bool,
    /// Print the lean.delta/v1 JSON contract instead of a table.
    #[arg(long)]
    json: bool,
    /// Count markers inside comments and list files using fallback line rules.
    #[arg(long)]
    comments: bool,
    /// Compute the engine's quality report (and cache it); without it a cached report is
    /// shown, or `unknown` with `not-computed`.
    #[arg(long)]
    quality: bool,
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

/// `lean.delta/v1` with the quality part from the engine, fields in contract order.
#[derive(Serialize)]
struct ContractFields<'a> {
    v: u32,
    kind: &'a str,
    status: &'a Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: &'a Option<String>,
    root: &'a str,
    base: &'a str,
    head: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    worktree: Option<bool>,
    files: &'a [lean_core::delta::FileChange],
    dependencies: &'a lean_core::delta::Dependencies,
    #[serde(skip_serializing_if = "Option::is_none")]
    sql: Option<&'a lean_core::delta::SqlDelta>,
    markers: &'a lean_core::delta::Markers,
    quality: &'a Quality,
    totals: &'a lean_core::delta::Totals,
    #[serde(skip_serializing_if = "Option::is_none")]
    comments: Option<&'a lean_core::Comments>,
}

fn contract<'a>(d: &'a Delta, quality: &'a Quality, worktree: bool) -> ContractFields<'a> {
    ContractFields {
        v: d.v,
        kind: d.kind,
        status: &d.status,
        reason: &d.reason,
        root: &d.root,
        base: &d.base,
        head: &d.head,
        worktree: worktree.then_some(true),
        files: &d.files,
        dependencies: &d.dependencies,
        sql: d.sql.as_ref(),
        markers: &d.markers,
        quality,
        totals: &d.totals,
        comments: d.comments.as_ref(),
    }
}

fn quality_line(q: &Quality) -> String {
    match q {
        Quality::Known { cached, report, .. } => {
            let mut out = format!(
                "quality: {} regressions ({} gating, {} minor){}\n",
                report.regressions,
                report.gating,
                report.minor,
                if *cached { ", cached" } else { "" }
            );
            for (check, languages) in [
                ("defect-shape", &report.unscanned_langs),
                ("api-surface", &report.api_unread),
                ("coupling", &report.coupling_unread_for_lang),
            ] {
                if !languages.is_empty() {
                    out.push_str(&format!("  {check} unscanned: {}\n", languages.join(", ")));
                }
            }
            for r in &report.rows {
                let at = match (&r.path, r.line) {
                    (Some(p), Some(l)) => format!(" {p}:{l}"),
                    _ => String::new(),
                };
                out.push_str(&format!(
                    "  {} {} {}{}  {} -> {}\n",
                    r.severity,
                    r.kind,
                    r.symbol,
                    at,
                    r.was.as_deref().unwrap_or("-"),
                    r.now.as_deref().unwrap_or("-")
                ));
            }
            out
        }
        Quality::Unknown { reason, .. } => format!("quality: unknown ({reason})\n"),
    }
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
    if let Some(sql) = &d.sql {
        for (label, rows) in [("added", &sql.added), ("removed", &sql.removed)] {
            for row in rows {
                out.push_str(&format!(
                    "SQL {label} {} {} {} in {}:{}\n",
                    row.operation, row.kind, row.name, row.path, row.line
                ));
            }
        }
        for u in &sql.unread {
            let coverage = if u.reason == "partial-sql" {
                "partially read"
            } else {
                "not read"
            };
            out.push_str(&format!("SQL {coverage} {} ({})\n", u.path, u.reason));
        }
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
    if let Some(coverage) = &d.comments {
        for path in &coverage.unsupported_files {
            out.push_str(&format!("comment scan unsupported (line rules): {path}\n"));
        }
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
    let comments: Option<lean_core::scan::CommentReader> =
        args.comments.then_some(lean_code::comments::ranges);
    let d = if args.worktree {
        if args.range.is_empty() || parse_range(&format!("{}..", args.range)).is_err() {
            diag!("alean: --worktree requires one base commit, for example HEAD");
            return ExitCode::from(2);
        }
        lean_core::delta::worktree_delta(&cwd, &args.range, comments)
    } else {
        let range = match parse_range(&args.range) {
            Ok(range) => range,
            Err(reason) => {
                diag!("alean: {reason}");
                return ExitCode::from(2);
            }
        };
        lean_core::delta::delta(&cwd, &range, comments)
    };
    if let Some(reason) = &d.reason {
        diag!("alean: {reason}");
        for note in &d.notes {
            diag!("alean: {note}");
        }
    }
    let q = if !args.worktree && d.status == Status::Known {
        let opts = Options {
            cache_dir: cache_dir(),
            compute: args.quality,
            limits: QUALITY_LIMITS,
        };
        quality(
            std::path::Path::new(&d.root),
            &d.base,
            &d.head,
            &PIN,
            &Context::from_env(),
            &opts,
        )
    } else {
        Quality::unknown("not-computed")
    };
    let out = if args.json {
        let mut s = serde_json::to_string_pretty(&contract(&d, &q, args.worktree))
            .expect("delta serializes");
        s.push('\n');
        s
    } else if d.status == Status::Known {
        let mut t = table(&d);
        t.push_str(&quality_line(&q));
        t
    } else {
        table(&d)
    };
    let mut stdout = std::io::stdout().lock();
    if let Err(e) = stdout
        .write_all(out.as_bytes())
        .and_then(|()| stdout.flush())
    {
        if e.kind() != std::io::ErrorKind::BrokenPipe {
            diag!("alean: writing the delta failed: {e}");
        }
        return ExitCode::from(3);
    }
    match d.status {
        // An unknown quality part fails the command only when it was asked for.
        Status::Known if args.quality && !q.is_known() => {
            if let Quality::Unknown { reason, .. } = &q {
                diag!("alean: quality: {reason}");
                if reason == "engine-missing" {
                    let ctx = Context {
                        cwd: std::path::PathBuf::from(&d.root),
                        ..Context::from_env()
                    };
                    crate::rw::explain_missing(&lean_engine::resolve(&PIN, &ctx), &ctx);
                }
            }
            ExitCode::from(3)
        }
        Status::Known => ExitCode::SUCCESS,
        Status::Unknown => ExitCode::from(3),
    }
}

#[test]
fn quality_line_names_the_languages_each_check_missed() {
    let line = |attrs: &str| {
        let xml = format!(
            r#"<quality-delta schema="ripwire.quality-delta/v1" base_ref="a" target_ref="b"
                regressions="0" gating="0" minor="0" {attrs}/>"#
        );
        quality_line(&Quality::Known {
            status: "known",
            cached: true,
            report: lean_engine::quality::parse_report(xml.as_bytes(), "a", "b", "e").unwrap(),
        })
    };
    let summary = "quality: 0 regressions (0 gating, 0 minor), cached\n";
    assert_eq!(line(""), summary);
    let attrs = r#"unscanned_langs="js,rs" api-unread="proto" coupling_unread_for_lang="go""#;
    assert_eq!(
        line(attrs),
        format!(
            "{summary}  defect-shape unscanned: js, rs\n  api-surface unscanned: proto\n  coupling unscanned: go\n"
        )
    );
}
