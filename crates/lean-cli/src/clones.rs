//! Read a directory directly, including untracked test helpers.
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use clap::Args;
use lean_code::Lang;
use lean_code::clones::{Detector, Group, Report};
use lean_core::MAX_FILE_BYTES;
use serde_json::json;

#[derive(Args)]
pub struct ClonesArgs {
    /// Directory to scan recursively. Skip symlinks in the tree.
    #[arg(default_value = ".")]
    dir: PathBuf,
    /// Print lean.clones/v1 JSON.
    #[arg(long)]
    json: bool,
    /// Show at most N groups, keeping full totals.
    #[arg(long, value_name = "N", default_value_t = 80)]
    limit: usize,
    /// Skip the first N groups.
    #[arg(long, value_name = "N", default_value_t = 0)]
    offset: usize,
}

#[derive(Default)]
struct Scan {
    files: usize,
    skipped: usize,
    report: Report,
}

fn scan(root: &Path) -> Result<Scan, &'static str> {
    let until = Instant::now() + Duration::from_secs(30);
    let root: PathBuf = root.components().collect();
    if !root.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err("expected a readable directory");
    }
    let mut pending = vec![PathBuf::new()];
    let mut sources = Vec::new();
    let mut scan = Scan::default();
    let mut budget = 200_000;
    while let Some(dir) = pending.pop() {
        let entries = fs::read_dir(root.join(&dir)).map_err(|_| "cannot read directory")?;
        for entry in entries {
            if budget == 0 || Instant::now() >= until {
                return Err("truncated");
            }
            budget -= 1;
            let entry = entry.map_err(|_| "cannot list directory")?;
            let ty = entry.file_type().map_err(|_| "cannot read file type")?;
            let path = dir.join(entry.file_name());
            if ty.is_dir() {
                if !matches!(
                    entry.file_name().to_str(),
                    Some(
                        ".git" | ".worktrees" | "target" | "node_modules" | ".venv" | "__pycache__"
                    )
                ) {
                    pending.push(path);
                }
            } else if ty.is_file() {
                let Some(name) = path.to_str() else {
                    scan.skipped += 1;
                    continue;
                };
                if let Some(lang) = Lang::of(name) {
                    sources.push((name.to_owned(), lang));
                }
            }
        }
    }
    sources.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let mut detector = Detector::default();
    for (name, lang) in sources {
        if Instant::now() >= until {
            return Err("truncated");
        }
        let path = root.join(&name);
        let meta = path
            .symlink_metadata()
            .map_err(|_| "cannot inspect source")?;
        if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
            scan.skipped += 1;
            continue;
        }
        let src = match fs::read_to_string(path) {
            Ok(s) if !s.contains(char::from(0)) => s,
            Err(e) if e.kind() != io::ErrorKind::InvalidData => return Err("cannot read source"),
            _ => {
                scan.skipped += 1;
                continue;
            }
        };
        detector.add(&name, lang, &src, until)?;
        scan.files += 1;
    }
    scan.report = detector.finish(until)?;
    Ok(scan)
}

const KIND: &str = "lean.clones";

fn printable(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_control() {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

fn escape(text: &str) -> String {
    printable(text)
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn group_json(r: &Report, g: &Group) -> serde_json::Value {
    let members: Vec<_> = g
        .members
        .iter()
        .map(|&id| {
            let m = &r.members[id];
            json!({"path":m.path,"name":m.name,"line":m.line,"end_line":m.end_line})
        })
        .collect();
    json!({"type": if g.similarity.is_some() {3} else {2}, "gid":g.gid,
        "tokens":g.tokens, "similarity":g.similarity, "members":members})
}

fn render(out: &mut impl Write, args: &ClonesArgs, xml: bool, scan: &Scan) -> io::Result<()> {
    let r = &scan.report;
    let total = r.groups.len();
    let start = args.offset.min(total);
    let limit = if args.limit == 0 { 80 } else { args.limit };
    let end = start.saturating_add(limit).min(total);
    let page = &r.groups[start..end];
    let exact = r.groups.partition_point(|g| g.similarity.is_none());
    let near = total - exact;
    let pct = (1000.0 * r.dup_loc as f64 / r.total_loc.max(1) as f64).round() / 10.0;
    let capped = page.len() != total;
    let root = args.dir.to_string_lossy();
    if args.json {
        let groups: Vec<_> = page.iter().map(|g| group_json(r, g)).collect();
        return writeln!(
            out,
            "{}",
            json!({
                "kind":KIND,"v":1,"status":"known","floor":true,"root":root,
                "files":scan.files,"skipped":scan.skipped,"total_loc":r.total_loc,
                "dup_loc":r.dup_loc,"dup_pct":pct,"type2":exact,"type3":near,
                "type3_capped":r.type3_capped,"clone_groups":r.clusters,
                "total":total,"shown":page.len(),"capped":capped,"offset":start,
                "limit":limit,"has_more":end<total,"next_offset":end,"groups":groups
            })
        );
    }
    if xml {
        writeln!(
            out,
            r#"<clones schema="{KIND}/v1" root="{}" groups="{exact}" type3="{near}" type3_capped="{}" clone_groups="{}" dup_loc="{}" total_loc="{}" dup_pct="{pct:.1}" total="{total}" shown="{}" capped="{}" offset="{start}" limit="{}" has_more="{}" next_offset="{end}" files="{}" skipped="{}" floor="1">"#,
            escape(&root),
            u8::from(r.type3_capped),
            r.clusters,
            r.dup_loc,
            r.total_loc,
            page.len(),
            u8::from(capped),
            limit,
            u8::from(end < total),
            scan.files,
            scan.skipped
        )?;
    }
    for g in page {
        let ty = if g.similarity.is_some() { 3 } else { 2 };
        if xml {
            write!(
                out,
                r#"<group type="{ty}" gid="{}" tokens="{}" n="{}""#,
                g.gid,
                g.tokens,
                g.members.len()
            )?;
            if let Some(score) = g.similarity {
                write!(out, r#" similarity="{score:.2}""#)?;
            }
            write!(out, ">")?;
        } else {
            write!(out, "Type {ty}  {} tokens", g.tokens)?;
            if let Some(score) = g.similarity {
                write!(out, "  {score:.0}% similar", score = score * 100.0)?;
            }
            writeln!(out)?;
        }
        for &id in &g.members {
            let m = &r.members[id];
            if xml {
                write!(
                    out,
                    r#"<f n="{}" p="{}:{}"/>"#,
                    escape(&m.name),
                    escape(&m.path),
                    m.line
                )?;
            } else {
                writeln!(
                    out,
                    "  {}:{}  {}",
                    printable(&m.path),
                    m.line,
                    printable(&m.name)
                )?;
            }
        }
        if xml {
            writeln!(out, "</group>")?;
        }
    }
    if xml {
        writeln!(out, "</clones>")
    } else {
        writeln!(
            out,
            "{} of {total} groups ({exact} exact, {near} near), {} of {} lines duplicated ({pct:.1}%), {} files, {} skipped",
            page.len(),
            r.dup_loc,
            r.total_loc,
            scan.files,
            scan.skipped
        )?;
        if r.type3_capped {
            writeln!(
                out,
                "Near-match budget reached. Scan a smaller directory for more pairs."
            )?;
        }
        Ok(())
    }
}

pub fn run(args: ClonesArgs, xml: bool) -> ExitCode {
    let mut out = io::stdout().lock();
    match scan(&args.dir) {
        Ok(scan) => match render(&mut out, &args, xml, &scan).and_then(|()| out.flush()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::from(3),
        },
        Err(reason) => {
            if args.json {
                let _ = writeln!(
                    out,
                    "{}",
                    json!({"kind":KIND,"v":1,"status":"unknown","reason":reason,
                        "root":args.dir.to_string_lossy()})
                );
            }
            eprintln!("alean: {reason}. Check the directory or narrow the scan.");
            ExitCode::from(3)
        }
    }
}
